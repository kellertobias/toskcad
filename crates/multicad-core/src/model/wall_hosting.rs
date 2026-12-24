//! The host relationship between a wall and the doors, windows and vertical
//! cutouts it carries. An opening is hosted by exactly the wall whose source
//! lists it, so this index is read from canonical wall definitions, never from
//! geometry. Moving a door or window to another wall is one transaction on
//! both walls, so the UI tree, MCP and file reopen see the same host.
use super::{
    CreatedBody, ModelPrepared,
    common::{error, revision},
    wall::{NewType, NewTypeKind, Opening, read_opening_type, read_wall, resolve_wall, walls},
};
use crate::{
    commands::{Actor, CommandError, Request, Session},
    document::{Document, DocumentError, EntityData, EntityId, Mutation},
};

/// What a wall-hosted opening is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostedKind {
    Door,
    Window,
    VerticalCutout,
}
impl HostedKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Door => "Door",
            Self::Window => "Window",
            Self::VerticalCutout => "Vertical cutout",
        }
    }
}

/// One opening and the wall that hosts it.
#[derive(Clone, Debug, PartialEq)]
pub struct HostedOpening {
    pub id: EntityId,
    /// The hosting wall feature.
    pub wall: EntityId,
    /// The hosting wall's output Part.
    pub part: EntityId,
    pub kind: HostedKind,
    /// The opening type's name, or the cutout kind.
    pub name: String,
    /// Zero-based wall segment.
    pub segment: usize,
}

fn kind_of(document: &Document, opening: &Opening) -> HostedKind {
    match read_opening_type(document, opening.opening_type).map(|t| t.kind) {
        Ok(kind) if kind.is_window() => HostedKind::Window,
        // A door, or a type that no longer reads: the wall itself reports
        // the broken type when it is evaluated.
        _ => HostedKind::Door,
    }
}

/// The openings hosted by one wall feature, in source order: doors and
/// windows first, then vertical cutouts.
pub fn wall_openings(
    document: &Document,
    wall: EntityId,
) -> Result<Vec<HostedOpening>, DocumentError> {
    let source = read_wall(document, wall)?;
    let part = source.output.body;
    let mut out = Vec::with_capacity(source.openings.len() + source.cutouts.len());
    for opening in &source.openings {
        let name = document
            .get(opening.opening_type)
            .map(|t| t.name.clone())
            .unwrap_or_else(|| "Missing opening type".into());
        out.push(HostedOpening {
            id: opening.id,
            wall,
            part,
            kind: kind_of(document, opening),
            name,
            segment: opening.segment,
        });
    }
    for cutout in &source.cutouts {
        out.push(HostedOpening {
            id: cutout.id,
            wall,
            part,
            kind: HostedKind::VerticalCutout,
            name: HostedKind::VerticalCutout.label().into(),
            segment: cutout.segment,
        });
    }
    Ok(out)
}

/// Every wall-hosted opening in the document. Walls that do not read are
/// skipped; their own evaluation reports why.
pub fn hosted_openings(document: &Document) -> Vec<HostedOpening> {
    walls(document)
        .filter_map(|wall| wall_openings(document, wall.id).ok())
        .flatten()
        .collect()
}

/// The wall hosting the opening or cutout with this identity, if any.
pub fn opening_host(document: &Document, id: EntityId) -> Option<HostedOpening> {
    if id.is_nil() {
        return None;
    }
    hosted_openings(document).into_iter().find(|o| o.id == id)
}

/// Stage moving a door or window from wall `from` to wall `to` as one
/// transaction on both walls. `opening` keeps the identity, type and size
/// overrides and carries its placement (segment and offset) on the new wall.
/// Both walls are planned and their openings checked before anything is
/// staged; a native evaluator still builds both solids.
pub fn prepare_rehost_opening(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    from: EntityId,
    to: EntityId,
    opening: &Opening,
) -> Result<ModelPrepared, CommandError> {
    prepare_rehost_opening_with_types(session, expected_revision, actor, from, to, &[], opening)
}

/// Rehost an opening and optionally create its new type in the same edit.
/// Only the type used by this opening may be created. Both walls are
/// validated against the resulting document before any change is committed.
pub fn prepare_rehost_opening_with_types(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    from: EntityId,
    to: EntityId,
    new_types: &[NewType],
    opening: &Opening,
) -> Result<ModelPrepared, CommandError> {
    revision(session, expected_revision)?;
    let document = session.document();
    if from == to {
        return Err(error(
            "Choose a different wall; edit the opening to move it along this wall",
        ));
    }
    let mut source = read_wall(document, from)?;
    let mut target = read_wall(document, to)?;
    let before = source.openings.len();
    source.openings.retain(|o| o.id != opening.id);
    if source.openings.len() == before {
        return Err(if source.cutouts.iter().any(|c| c.id == opening.id) {
            error("A vertical cutout cannot move to another wall; remove it and place a new one")
        } else {
            error("This wall hosts no door or window with that identity")
        });
    }
    if opening.id.is_nil() || target.has_opening(opening.id) {
        return Err(error("The target wall already uses that opening identity"));
    }
    if source.level != target.level {
        return Err(error(
            "The target wall is on another level; move openings between walls on one level",
        ));
    }
    target.openings.push(opening.clone());
    let mut edits = match new_types {
        [] => Vec::new(),
        [ty] if ty.id == opening.opening_type && matches!(ty.kind, NewTypeKind::Opening(_)) => {
            if document.get(ty.id).is_some() {
                return Err(error("New type identities must be new"));
            }
            vec![Mutation::Insert(ty.entity()?)]
        }
        _ => return Err(error("Only the moved opening's new type can be created")),
    };
    for (feature, wall) in [(from, &source), (to, &target)] {
        wall.validate()?;
        let mut entity = document
            .get(feature)
            .ok_or_else(|| error("Wall is missing"))?
            .clone();
        let EntityData::Feature { suppressed, .. } = entity.data else {
            return Err(error("Wall is not a feature"));
        };
        entity.data = EntityData::Feature {
            definition: wall.definition()?,
            inputs: wall.inputs(),
            suppressed,
        };
        edits.push(Mutation::Replace(entity));
    }
    let candidate = document.edited(&edits)?;
    let parameters = crate::parameters::evaluate(&candidate)?;
    for wall in [&source, &target] {
        let resolved = resolve_wall(&candidate, &parameters, wall)?;
        resolved.check_openings(&resolved.plan()?)?;
    }
    let noun = match kind_of(&candidate, opening) {
        HostedKind::Window => "window",
        _ => "door",
    };
    let target_name = document
        .get(target.output.body)
        .map(|part| part.name.as_str())
        .unwrap_or("wall");
    let prepared = session.prepare(Request {
        expected_revision,
        actor,
        label: format!("Move {noun} to {target_name}"),
        edits,
    })?;
    Ok(ModelPrepared {
        prepared,
        outputs: vec![
            CreatedBody {
                feature: from,
                body: source.output.body,
            },
            CreatedBody {
                feature: to,
                body: target.output.body,
            },
        ],
    })
}

/// The default placement of a moved opening on its new wall: the first
/// segment, centered along it. The caller may adjust it before staging.
pub fn centered_on_first_segment(
    document: &Document,
    to: EntityId,
    width_mm: f64,
) -> Result<f64, CommandError> {
    let wall = read_wall(document, to)?;
    let parameters = crate::parameters::evaluate(document)?;
    let resolved = resolve_wall(document, &parameters, &wall)?;
    let plan = resolved.plan()?;
    let segment = plan
        .segments
        .first()
        .ok_or_else(|| error("The target wall has no segment"))?;
    Ok(((segment.length_mm - width_mm) / 2.).max(0.))
}

/// The plan footprint of a hosted opening or cutout in world X/Y
/// millimetres: the rectangle it cuts through the wall band, counter-
/// clockwise from the start jamb on the right face. `None` when no current
/// wall hosts it or the wall does not resolve.
pub fn opening_footprint(
    document: &Document,
    parameters: &crate::parameters::EvaluatedParameters,
    id: EntityId,
) -> Option<[[f64; 2]; 4]> {
    let host = opening_host(document, id)?;
    let wall = resolve_wall(document, parameters, &read_wall(document, host.wall).ok()?).ok()?;
    let plan = wall.plan().ok()?;
    let ([a, b], [low, high]) = if let Some(o) = wall.openings.iter().find(|o| o.id == id) {
        (
            [o.offset_mm, o.offset_mm + o.width_mm],
            [plan.right_mm, plan.left_mm],
        )
    } else {
        let c = wall.cutouts.iter().find(|c| c.id == id)?;
        wall.cutout_span(&plan, c)
    };
    let seg = plan.segments.get(host.segment)?;
    let at = |along: f64, across: f64| {
        [
            seg.start[0] + seg.direction[0] * along + seg.normal[0] * across,
            seg.start[1] + seg.direction[1] * along + seg.normal[1] * across,
        ]
    };
    Some([at(a, low), at(b, low), at(b, high), at(a, high)])
}

#[cfg(test)]
mod tests {
    use super::super::{
        BodyOutput, Hinge, Justification, OpeningKind, OpeningTypeDefinition, Swing,
        TrackDoorStyle, VerticalCutout, WallChange, WallDefinition, WallFace, WallOpeningChange,
        WallRequest, WallTypeDefinition, WindowPanel, WindowPanelMotion, length,
        prepare_opening_type, prepare_opening_type_edit, prepare_wall_change, prepare_wall_opening,
    };
    use super::*;
    use crate::commands::Channel;

    fn actor() -> Actor {
        Actor::local(Channel::Ui)
    }
    struct Fixture {
        session: Session,
        walls: [EntityId; 2],
        door: EntityId,
        window: EntityId,
    }
    /// Two parallel 6 m walls, 3 m apart, and a door and window type.
    fn fixture() -> Fixture {
        let mut session = Session::new(Document::new("Hosting").unwrap()).unwrap();
        let ty = NewType::new(
            "Block 200",
            NewTypeKind::Wall(WallTypeDefinition {
                thickness: length(200.),
                height: length(2500.),
                justification: Justification::Center,
                material: None,
            }),
        );
        let opening = |name: &str, kind, w, h, s| {
            NewType::new(
                name,
                NewTypeKind::Opening(OpeningTypeDefinition {
                    kind,
                    width: length(w),
                    height: length(h),
                    sill: length(s),
                }),
            )
        };
        let door = opening(
            "Door 900",
            OpeningKind::Door {
                hinge: Hinge::Start,
                swing: Swing::Left,
            },
            900.,
            2100.,
            0.,
        );
        let window = opening("Window 1200", OpeningKind::Window, 1200., 1200., 900.);
        let mut types = vec![ty.clone(), door.clone(), window.clone()];
        let mut ids = vec![];
        for (name, y) in [("North wall", 3000.), ("South wall", 0.)] {
            let request = WallRequest::new(
                name,
                WallDefinition {
                    route: None,
                    tilt_deg: 0.,
                    stair_cut: None,
                    automatic_slab: false,
                    layer_placement: None,
                    output: BodyOutput {
                        body: EntityId::new(),
                    },
                    wall_type: ty.id,
                    path: vec![[length(0.), length(y)], [length(6000.), length(y)]],
                    closed: false,
                    level: super::super::levels(session.document())
                        .next()
                        .map(|level| level.id),
                    base_z: length(0.),
                    thickness: None,
                    height: None,
                    justification: None,
                    openings: vec![],
                    cutouts: vec![],
                },
            );
            let prepared = prepare_wall_change(
                &session,
                session.revision(),
                actor(),
                &types,
                &WallChange::Create(&request),
            )
            .unwrap();
            session.commit(prepared.prepared).unwrap();
            types.clear();
            ids.push(request.feature);
        }
        Fixture {
            session,
            walls: [ids[0], ids[1]],
            door: door.id,
            window: window.id,
        }
    }
    fn opening(ty: EntityId, offset: f64) -> Opening {
        Opening {
            door_orientation: None,
            id: EntityId::new(),
            opening_type: ty,
            segment: 0,
            offset: length(offset),
            width: None,
            height: None,
            sill: None,
        }
    }
    fn add(f: &mut Fixture, wall: EntityId, change: WallOpeningChange) {
        let prepared = prepare_wall_opening(
            &f.session,
            f.session.revision(),
            actor(),
            wall,
            &[],
            &change,
        )
        .unwrap();
        f.session.commit(prepared.prepared).unwrap();
    }

    fn window_panels_type() -> OpeningTypeDefinition {
        let panels = vec![
            WindowPanel {
                width_mm: 430.,
                motion: WindowPanelMotion::Hinged {
                    hinge: Hinge::Start,
                },
            },
            WindowPanel {
                width_mm: 870.,
                motion: WindowPanelMotion::Hinged { hinge: Hinge::End },
            },
        ];
        OpeningTypeDefinition {
            kind: OpeningKind::PanelWindow { panels },
            width: length(1300.),
            height: length(950.),
            sill: length(860.),
        }
    }

    fn resolved_opening(
        session: &Session,
        wall: EntityId,
        id: EntityId,
    ) -> super::super::ResolvedOpening {
        let document = session.document();
        let source = read_wall(document, wall).unwrap();
        resolve_wall(document, session.parameters(), &source)
            .unwrap()
            .openings
            .into_iter()
            .find(|opening| opening.id == id)
            .unwrap()
    }

    #[test]
    fn rehost_and_change_door_mechanism_validate_and_undo_together() {
        let mut f = fixture();
        let [north, south] = f.walls;
        let mut moved = opening(f.door, 1200.);
        add(&mut f, north, WallOpeningChange::AddOpening(moved.clone()));
        let before = f.session.document().clone();
        let revision = f.session.revision();
        let kind = OpeningKind::TrackDoor {
            style: TrackDoorStyle::Bypass,
        };
        let ty = NewType::new(
            "Sliding",
            NewTypeKind::Opening(OpeningTypeDefinition {
                kind: kind.clone(),
                width: length(1800.),
                height: length(2100.),
                sill: length(0.),
            }),
        );
        let prepare = |door: &Opening| {
            prepare_rehost_opening_with_types(
                &f.session,
                revision,
                actor(),
                north,
                south,
                std::slice::from_ref(&ty),
                door,
            )
        };
        assert!(prepare(&moved).is_err(), "reject an unrelated type");
        moved.opening_type = ty.id;
        moved.offset = length(5000.);
        assert!(
            prepare(&moved).is_err(),
            "reject an overrun on the new host"
        );
        moved.offset = length(1000.);
        let prepared = prepare(&moved).unwrap();
        assert_eq!(f.session.document(), &before);
        f.session.commit(prepared.prepared).unwrap();
        assert_eq!(f.session.revision(), revision + 1);
        assert_eq!(resolved_opening(&f.session, south, moved.id).kind, kind);
        assert!(
            wall_openings(f.session.document(), north)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            opening_host(f.session.document(), moved.id).unwrap().wall,
            south
        );
        f.session.undo(f.session.revision(), actor()).unwrap();
        assert_eq!(f.session.document(), &before);
    }

    #[test]
    fn configured_window_types_remain_shared_across_wall_placements_and_project_reopen() {
        use crate::project_file::{self, FileLimits, ProjectFile};

        let mut f = fixture();
        let [north, south] = f.walls;
        let mut legacy = opening(f.window, 3400.);
        legacy.width = Some(length(1250.));
        legacy.sill = Some(length(850.));
        add(&mut f, north, WallOpeningChange::AddOpening(legacy.clone()));
        let mut window_type = window_panels_type();
        let (shared, prepared) = prepare_opening_type(
            &f.session,
            f.session.revision(),
            actor(),
            "Unequal casement",
            &window_type,
        )
        .unwrap();
        let limits = FileLimits::default();
        let supported = project_file::supported_capabilities();
        let mut old_supported = supported.clone();
        assert!(old_supported.remove(super::super::WINDOW_PANELS_CAPABILITY));
        let legacy_project = ProjectFile::new(f.session.document().clone()).unwrap();
        assert!(
            !legacy_project
                .capabilities()
                .contains(super::super::WINDOW_PANELS_CAPABILITY)
        );
        let mut legacy_bytes = vec![];
        project_file::write(&legacy_project, &mut legacy_bytes, limits).unwrap();
        let old_opened =
            project_file::read(&mut legacy_bytes.as_slice(), limits, &old_supported).unwrap();
        let old_opened = Session::new(old_opened.project.document).unwrap();
        assert_eq!(old_opened.document(), f.session.document());
        let old_resolved = resolved_opening(&old_opened, north, legacy.id);
        assert_eq!(old_resolved.kind, OpeningKind::Window);
        assert_eq!(
            (
                old_resolved.offset_mm,
                old_resolved.width_mm,
                old_resolved.sill_mm
            ),
            (3400., 1250., 850.)
        );
        f.session.commit(prepared).unwrap();

        let a = opening(shared, 600.);
        let b = opening(shared, 2200.);
        add(&mut f, north, WallOpeningChange::AddOpening(a.clone()));
        add(&mut f, south, WallOpeningChange::AddOpening(b.clone()));
        let OpeningKind::PanelWindow { panels } = &mut window_type.kind else {
            unreachable!()
        };
        panels[1].width_mm = 920.;
        window_type.width = length(1350.);
        let edited = prepare_opening_type_edit(
            &f.session,
            f.session.revision(),
            actor(),
            shared,
            &window_type,
        )
        .unwrap();
        f.session.commit(edited).unwrap();

        let project = ProjectFile::new(f.session.document().clone()).unwrap();
        assert!(
            project
                .capabilities()
                .contains(super::super::WINDOW_PANELS_CAPABILITY)
        );
        let mut bytes = vec![];
        project_file::write(&project, &mut bytes, limits).unwrap();
        let missing = project_file::read(&mut bytes.as_slice(), limits, &old_supported)
            .expect_err("an older reader must refuse a configured window project");
        assert!(
            missing.contains(super::super::WINDOW_PANELS_CAPABILITY),
            "{missing}"
        );
        let reopened = project_file::read(&mut bytes.as_slice(), limits, &supported).unwrap();
        let opened = Session::new(reopened.project.document).unwrap();
        assert_eq!(
            opened.document().get(shared).unwrap().name,
            "Unequal casement"
        );
        assert_eq!(
            read_opening_type(opened.document(), shared).unwrap(),
            window_type
        );
        for (wall, original) in [(north, &a), (south, &b)] {
            let placed = read_wall(opened.document(), wall).unwrap();
            assert!(placed.openings.contains(original));
            let resolved = resolved_opening(&opened, wall, original.id);
            assert_eq!(resolved.width_mm, 1350.);
            assert_eq!(resolved.kind, window_type.kind);
            assert_eq!(kind_of(opened.document(), original), HostedKind::Window);
        }
        let resolved = resolved_opening(&opened, north, legacy.id);
        assert_eq!(resolved.kind, OpeningKind::Window);
        assert_eq!(
            (resolved.offset_mm, resolved.width_mm, resolved.sill_mm),
            (3400., 1250., 850.)
        );
    }

    #[test]
    fn configured_window_rejects_mismatched_or_invalid_type_width_and_placement_override() {
        let mut f = fixture();
        let [wall, _] = f.walls;
        let mut definition = window_panels_type();
        definition.width = length(1000.);
        assert!(definition.validate().is_err());
        definition.width = length(1300.);
        let OpeningKind::PanelWindow { panels } = &mut definition.kind else {
            unreachable!()
        };
        assert!(WindowPanel::total_width_mm(&[]).is_err());
        assert!(
            WindowPanel::total_width_mm(&[WindowPanel {
                width_mm: f64::NAN,
                motion: WindowPanelMotion::Sliding {
                    direction: Hinge::End
                },
            }])
            .is_err()
        );
        panels[0].width_mm = 0.5;
        assert!(definition.validate().is_err());
        let definition = window_panels_type();
        let (shared, prepared) = prepare_opening_type(
            &f.session,
            f.session.revision(),
            actor(),
            "Fixed panel widths",
            &definition,
        )
        .unwrap();
        f.session.commit(prepared).unwrap();
        let before = f.session.document().clone();
        let mut instance = opening(shared, 700.);
        instance.width = Some(length(1400.));
        assert!(
            prepare_wall_opening(
                &f.session,
                f.session.revision(),
                actor(),
                wall,
                &[],
                &WallOpeningChange::AddOpening(instance)
            )
            .unwrap_err()
            .to_string()
            .contains("Edit the window type's panel widths")
        );
        assert_eq!(f.session.document(), &before);
    }

    #[test]
    fn configured_window_type_requires_valid_height_and_sill_before_placement() {
        use crate::{
            constraint_sketch::Dimension,
            document::{Entity, Mutation},
            parameters::BoundExpression,
        };
        let mut document = Document::new("Window catalog").unwrap();
        let parameter = |name, expression: &str| {
            Mutation::Insert(Entity::new(
                name,
                EntityData::Parameter {
                    expression: expression.into(),
                    unit: "mm".into(),
                    exposed: true,
                    inputs: vec![],
                },
            ))
        };
        document = document
            .edited(&[parameter("positive", "900"), parameter("negative", "-9")])
            .unwrap();
        let mut session = Session::new(document.clone()).unwrap();
        let bound = |expression| Dimension::Expression {
            expression: BoundExpression::bind(&document, expression, "mm", None).unwrap(),
        };
        for (height, sill) in [
            (length(0.), length(850.)),
            (length(900.), length(-10.)),
            (bound("=$negative"), bound("=$positive")),
            (bound("=$positive"), bound("=$negative")),
        ] {
            let ty = OpeningTypeDefinition {
                height,
                sill,
                ..window_panels_type()
            };
            let refused = prepare_opening_type(&session, 0, actor(), "Unplaceable", &ty)
                .expect_err("The unusable default must be refused before the type is saved");
            assert!(
                refused
                    .to_string()
                    .contains("positive height and a non-negative sill")
            );
            assert_eq!(session.document(), &document);
        }

        let configured = OpeningTypeDefinition {
            height: bound("=$positive"),
            sill: length(0.),
            ..window_panels_type()
        };
        let (id, prepared) =
            prepare_opening_type(&session, 0, actor(), "Usable", &configured).unwrap();
        session.commit(prepared).unwrap();
        let saved = session.document().clone();
        assert_eq!(read_opening_type(&saved, id).unwrap(), configured);
        let invalid_edit = OpeningTypeDefinition {
            sill: bound("=$negative"),
            ..configured
        };
        assert!(prepare_opening_type_edit(&session, 1, actor(), id, &invalid_edit).is_err());
        assert_eq!(session.document(), &saved);

        // A pre-panel template keeps its original source-only type behavior.
        let legacy = OpeningTypeDefinition {
            kind: OpeningKind::Window,
            ..invalid_edit
        };
        assert!(prepare_opening_type(&session, 1, actor(), "Legacy", &legacy).is_ok());
    }

    #[test]
    fn hosted_openings_follow_the_wall_source_through_add_remove_and_rehost() {
        let mut f = fixture();
        let [north, south] = f.walls;
        assert!(hosted_openings(f.session.document()).is_empty());
        let door = opening(f.door, 1000.);
        let window = opening(f.window, 3000.);
        let cutout = VerticalCutout {
            id: EntityId::new(),
            segment: 0,
            offset: length(5000.),
            width: length(300.),
            depth: Some(length(50.)),
            face: WallFace::Left,
        };
        add(&mut f, north, WallOpeningChange::AddOpening(door.clone()));
        add(&mut f, north, WallOpeningChange::AddOpening(window.clone()));
        add(&mut f, south, WallOpeningChange::AddCutout(cutout.clone()));
        let document = f.session.document();
        let north_part = read_wall(document, north).unwrap().output.body;
        let listed = wall_openings(document, north).unwrap();
        assert_eq!(
            listed
                .iter()
                .map(|o| (o.id, o.kind, o.name.as_str(), o.part))
                .collect::<Vec<_>>(),
            vec![
                (door.id, HostedKind::Door, "Door 900", north_part),
                (window.id, HostedKind::Window, "Window 1200", north_part),
            ]
        );
        let host = opening_host(document, cutout.id).unwrap();
        assert_eq!(
            (host.wall, host.kind, host.name.as_str()),
            (south, HostedKind::VerticalCutout, "Vertical cutout")
        );
        assert_eq!(opening_host(document, EntityId::new()), None);
        // The north wall runs along +X at y = 3000 and is 200 mm thick; its
        // left face is +Y. The door spans x 1000–1900 across the band.
        let parameters = crate::parameters::evaluate(document).unwrap();
        assert_eq!(
            opening_footprint(document, &parameters, door.id),
            Some([
                [1000., 2900.],
                [1900., 2900.],
                [1900., 3100.],
                [1000., 3100.]
            ])
        );
        // A 50 mm chase on the left face of the south wall (y = 0).
        assert_eq!(
            opening_footprint(document, &parameters, cutout.id),
            Some([[5000., 50.], [5300., 50.], [5300., 100.], [5000., 100.]])
        );
        assert_eq!(
            opening_footprint(document, &parameters, EntityId::new()),
            None
        );

        // Rehost the door: one transaction on both walls, identity kept.
        let mut moved = door.clone();
        moved.offset = length(centered_on_first_segment(document, south, 900.).unwrap());
        assert_eq!(moved.offset, length(2550.));
        let revision = f.session.revision();
        let prepared =
            prepare_rehost_opening(&f.session, revision, actor(), north, south, &moved).unwrap();
        assert_eq!(
            prepared
                .outputs
                .iter()
                .map(|o| o.feature)
                .collect::<Vec<_>>(),
            vec![north, south]
        );
        f.session.commit(prepared.prepared).unwrap();
        assert_eq!(f.session.revision(), revision + 1);
        assert_eq!(
            f.session.activity().last().map(|a| a.label.as_str()),
            Some("Move door to South wall")
        );
        let document = f.session.document();
        assert_eq!(opening_host(document, door.id).unwrap().wall, south);
        assert_eq!(
            wall_openings(document, north)
                .unwrap()
                .iter()
                .map(|o| o.id)
                .collect::<Vec<_>>(),
            vec![window.id]
        );
        assert_eq!(
            read_wall(document, south).unwrap().openings,
            vec![moved.clone()]
        );

        // Undo restores the original host in one step.
        f.session.undo(f.session.revision(), actor()).unwrap();
        assert_eq!(
            opening_host(f.session.document(), door.id).unwrap().wall,
            north
        );

        // Removing the window leaves only the door listed on the north wall.
        add(&mut f, north, WallOpeningChange::Remove(window.id));
        assert_eq!(opening_host(f.session.document(), window.id), None);

        // The host relationship is file source: save and reopen keep it.
        let hosted = hosted_openings(f.session.document());
        assert_eq!(hosted.len(), 2);
        let file = crate::project_file::ProjectFile::new(f.session.document().clone()).unwrap();
        let mut bytes = vec![];
        crate::project_file::write(&file, &mut bytes, Default::default()).unwrap();
        let reopened = crate::project_file::read(
            &mut bytes.as_slice(),
            Default::default(),
            &crate::project_file::supported_capabilities(),
        )
        .unwrap()
        .project
        .document;
        assert_eq!(hosted_openings(&reopened), hosted);
    }

    #[test]
    fn refused_rehosts_stage_nothing() {
        let mut f = fixture();
        let [north, south] = f.walls;
        let door = opening(f.door, 1000.);
        add(&mut f, north, WallOpeningChange::AddOpening(door.clone()));
        let cutout = VerticalCutout {
            id: EntityId::new(),
            segment: 0,
            offset: length(4000.),
            width: length(300.),
            depth: Some(length(50.)),
            face: WallFace::Left,
        };
        add(&mut f, north, WallOpeningChange::AddCutout(cutout.clone()));
        let before = f.session.document().clone();
        let revision = f.session.revision();
        let refused = |from, to, o: &Opening| {
            prepare_rehost_opening(&f.session, revision, actor(), from, to, o)
                .unwrap_err()
                .to_string()
        };
        assert!(refused(north, north, &door).contains("different wall"));
        assert!(refused(south, north, &door).contains("no door or window"));
        let as_opening = Opening {
            id: cutout.id,
            ..door.clone()
        };
        assert!(refused(north, south, &as_opening).contains("vertical cutout"));
        let mut misfit = door.clone();
        misfit.offset = length(5500.);
        assert!(!refused(north, south, &misfit).is_empty());
        assert_eq!(f.session.document(), &before);
    }
}
