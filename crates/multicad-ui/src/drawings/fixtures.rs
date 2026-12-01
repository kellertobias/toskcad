//! Fixture-table setup editor in Drawings (CAD-102, optional). It authors
//! only fixture-table data through the typed commands: the table grid and
//! inventory, how the weldment frame lies on the table, and fixtures placed
//! by hand or by the native auto-solver. Member footprints, contacts, the
//! solver and the plan annotations are built natively behind the drawing
//! backend; the UI never evaluates geometry. Placing a plan replaces that
//! setup's earlier plan on the page as one undoable page edit.
//!
//! Positions are authored setup guidance; nothing here analyzes
//! distortion, strength, clamping or fixture safety.
use super::*;
use multicad_core::{
    drawings::{Annotation, DrawingStamp},
    model::{
        self, FixtureKind, FixturePosition, FixtureSetup, FixtureTable, FixtureType, PlacedFixture,
        SETUP_GUIDANCE, SetupScope, TableGrid,
    },
    project_file::ContentHash,
};

/// Where a fixture plan goes on the page and at what scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FixturePlanSpec {
    /// Paper position of the table origin (lower-left table corner).
    pub origin_mm: [f64; 2],
    /// Paper millimeters per table millimeter.
    pub scale: f64,
    /// Top-left paper position of the fixture location table.
    pub table_mm: [f64; 2],
}
/// What the native backend builds for one setup and source snapshot.
#[derive(Clone, Debug, PartialEq)]
pub struct FixtureRequest {
    pub setup: EntityId,
    /// Also run the auto-solver.
    pub solve: bool,
    /// Also build the plan annotations.
    pub plan: Option<FixturePlanSpec>,
}
/// A setup evaluated natively.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FixtureOutcome {
    /// One line per placed fixture: ID, type, position, height, contacts.
    pub fixtures: Vec<String>,
    pub findings: Vec<String>,
    pub members: usize,
    pub welds: usize,
    pub missing_contacts: usize,
    pub total_spread: f64,
    pub total_gap_mm: f64,
    pub fixtures_used: usize,
    /// The solver's complete fixture list, when solving was requested.
    pub solved: Option<Vec<PlacedFixture>>,
    /// The plan annotations, when a plan was requested.
    pub plan: Option<Vec<Annotation>>,
}
pub struct FixtureReply {
    pub stamp: DrawingStamp,
    pub request: FixtureRequest,
    pub result: Result<FixtureOutcome, String>,
}

/// Waiting for a native result before committing.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Pending {
    Solve,
    Plan { page: EntityId },
}
pub(super) struct FixtureState {
    pub open: bool,
    /// The table and setup being edited; none while creating new ones.
    pub table: Option<EntityId>,
    pub setup: Option<EntityId>,
    pub table_name: String,
    pub table_form: FixtureTable,
    pub setup_name: String,
    pub frame: Option<EntityId>,
    pub setup_form: Option<FixtureSetup>,
    /// New fixture: inventory index, hole and spacer position.
    pub new_kind: usize,
    pub new_hole: [u32; 2],
    pub new_turn: bool,
    pub new_center: [f64; 2],
    pub new_angle: f64,
    pub plan: FixturePlanSpec,
    requested: Option<(DrawingStamp, FixtureRequest)>,
    current: Option<(DrawingStamp, FixtureRequest, Result<FixtureOutcome, String>)>,
    pending: Option<Pending>,
    pub error: Option<String>,
    pub notice: Option<String>,
}
/// A 1200 × 800 table with a 100 mm grid of Ø28 holes and a small kit.
pub fn default_table() -> FixtureTable {
    FixtureTable {
        grid: TableGrid {
            pitch_mm: [100., 100.],
            hole_diameter_mm: 28.,
            holes: [12, 8],
            first_hole_mm: [50., 50.],
        },
        size_mm: None,
        fixtures: vec![
            FixtureType {
                id: EntityId::new(),
                name: "Round peg Ø50".into(),
                kind: FixtureKind::RoundPeg {
                    outer_diameter_mm: 50.,
                },
                height_mm: 50.,
                quantity: 8,
            },
            FixtureType {
                id: EntityId::new(),
                name: "Stop 2×1".into(),
                kind: FixtureKind::RectangularPeg {
                    holes: [2, 1],
                    size_mm: [150., 50.],
                },
                height_mm: 60.,
                quantity: 2,
            },
            FixtureType {
                id: EntityId::new(),
                name: "Spacer 10".into(),
                kind: FixtureKind::Spacer {
                    thickness_mm: 10.,
                    length_mm: 40.,
                },
                height_mm: 30.,
                quantity: 6,
            },
        ],
        notes: String::new(),
    }
}
impl Default for FixtureState {
    fn default() -> Self {
        Self {
            open: false,
            table: None,
            setup: None,
            table_name: "Fixture table".into(),
            table_form: default_table(),
            setup_name: "Fixture setup".into(),
            frame: None,
            setup_form: None,
            new_kind: 0,
            new_hole: [0, 0],
            new_turn: false,
            new_center: [0., 0.],
            new_angle: 0.,
            plan: FixturePlanSpec {
                origin_mm: [15., 100.],
                scale: 0.1,
                table_mm: [15., 110.],
            },
            requested: None,
            current: None,
            pending: None,
            error: None,
            notice: None,
        }
    }
}

fn stamp(session: &Session) -> Result<DrawingStamp, String> {
    Ok(DrawingStamp {
        document: session.document().id(),
        revision: session.revision(),
        source_hash: ContentHash::document(session.document())?,
    })
}
fn next_mark(setup: &FixtureSetup) -> String {
    (1..)
        .map(|n| format!("F{n}"))
        .find(|m| !setup.fixtures.iter().any(|f| f.mark.trim() == m))
        .expect("a free fixture ID")
}

impl DrawingEditor {
    /// Load a table and setup into the forms.
    pub fn select_fixture_setup(
        &mut self,
        session: &Session,
        setup: Option<EntityId>,
    ) -> Result<(), String> {
        let f = &mut self.fixtures;
        f.current = None;
        f.requested = None;
        f.pending = None;
        let document = session.document();
        let Some(id) = setup else {
            f.setup = None;
            f.setup_form = None;
            return Ok(());
        };
        let s = model::read_fixture_setup(document, id).map_err(|e| e.to_string())?;
        f.table_form = model::read_fixture_table(document, s.table).map_err(|e| e.to_string())?;
        f.table = Some(s.table);
        f.table_name = document
            .get(s.table)
            .map(|e| e.name.clone())
            .unwrap_or_default();
        f.setup_name = document.get(id).map(|e| e.name.clone()).unwrap_or_default();
        f.frame = match s.scope {
            SetupScope::Frame { frame } => Some(frame),
            SetupScope::Parts { .. } => None,
        };
        f.setup = Some(id);
        f.setup_form = Some(s);
        Ok(())
    }
    /// Create or update the table from its form; one undoable edit.
    pub fn save_fixture_table(
        &mut self,
        session: &mut Session,
        channel: Channel,
    ) -> Result<String, String> {
        let f = &mut self.fixtures;
        let (id, prepared) = model::prepare_fixture_table(
            session,
            session.revision(),
            Actor::local(channel),
            f.table,
            &f.table_name,
            &f.table_form,
        )
        .map_err(|e| e.to_string())?;
        session.commit(prepared).map_err(|e| e.to_string())?;
        let created = f.table.is_none();
        f.table = Some(id);
        Ok(if created {
            "Fixture table added · one Undo step".into()
        } else {
            "Fixture table saved · one Undo step".into()
        })
    }
    /// Start a setup for the chosen frame on the saved table (not yet
    /// committed).
    pub fn new_fixture_setup(&mut self, frame: EntityId) -> Result<(), String> {
        let table = self.fixtures.table.ok_or("Save the fixture table first")?;
        self.fixtures.frame = Some(frame);
        self.fixtures.setup = None;
        self.fixtures.setup_form = Some(FixtureSetup::new(table, SetupScope::Frame { frame }));
        Ok(())
    }
    /// Add a fixture of the chosen inventory type to the setup form: pegs at
    /// the chosen hole, spacers at the chosen center and angle.
    pub fn add_fixture(&mut self) -> Result<String, String> {
        let f = &mut self.fixtures;
        let setup = f.setup_form.as_mut().ok_or("Start a setup first")?;
        let kind = f
            .table_form
            .fixtures
            .get(f.new_kind)
            .ok_or("Choose a fixture type")?;
        let position = match kind.kind {
            FixtureKind::Spacer { .. } => FixturePosition::Free {
                center_mm: f.new_center,
                angle_deg: f.new_angle,
            },
            FixtureKind::RoundPeg { .. } => FixturePosition::Hole {
                hole: f.new_hole,
                quarter_turn: false,
            },
            FixtureKind::RectangularPeg { .. } => FixturePosition::Hole {
                hole: f.new_hole,
                quarter_turn: f.new_turn,
            },
        };
        let candidate = {
            let mut s = setup.clone();
            s.fixtures
                .push(PlacedFixture::new(next_mark(setup), kind.id, position));
            s
        };
        candidate
            .validate_on(&f.table_form)
            .map_err(|e| e.to_string())?;
        let mark = candidate
            .fixtures
            .last()
            .map(|x| x.mark.clone())
            .unwrap_or_default();
        *setup = candidate;
        Ok(format!("{mark} added; Save setup to keep it"))
    }
    /// Commit the setup form; one undoable edit.
    pub fn save_fixture_setup(
        &mut self,
        session: &mut Session,
        channel: Channel,
    ) -> Result<String, String> {
        let f = &mut self.fixtures;
        let setup = f.setup_form.clone().ok_or("Start a setup first")?;
        let (id, prepared) = model::prepare_fixture_setup(
            session,
            session.revision(),
            Actor::local(channel),
            f.setup,
            &f.setup_name,
            &setup,
        )
        .map_err(|e| e.to_string())?;
        session.commit(prepared).map_err(|e| e.to_string())?;
        f.setup = Some(id);
        Ok("Fixture setup saved · one Undo step".into())
    }
    /// Ask the native solver for fixtures; the result commits the setup
    /// when it arrives.
    pub fn auto_place_fixtures(&mut self, session: &Session) -> Result<String, String> {
        let setup = self.fixtures.setup.ok_or("Save the setup first")?;
        if self.fixtures.setup_form.as_ref()
            != model::read_fixture_setup(session.document(), setup)
                .ok()
                .as_ref()
        {
            return Err("Save or reload the setup first".into());
        }
        self.request_fixture(
            session,
            FixtureRequest {
                setup,
                solve: true,
                plan: None,
            },
        )?;
        self.fixtures.pending = Some(Pending::Solve);
        Ok("Placing fixtures…".into())
    }
    /// Ask for the plan of the saved setup on the selected page; it is
    /// placed when it arrives.
    pub fn place_fixture_plan(&mut self, session: &Session) -> Result<String, String> {
        if self.dirty() {
            return Err("Apply or discard page edits first".into());
        }
        let page = self.selected.ok_or("Select a page first")?;
        let setup = self.fixtures.setup.ok_or("Save the setup first")?;
        self.request_fixture(
            session,
            FixtureRequest {
                setup,
                solve: false,
                plan: Some(self.fixtures.plan),
            },
        )?;
        self.fixtures.pending = Some(Pending::Plan { page });
        Ok("Building the fixture plan…".into())
    }
    fn request_fixture(
        &mut self,
        session: &Session,
        request: FixtureRequest,
    ) -> Result<(), String> {
        let stamp = stamp(session)?;
        let backend = self
            .feed
            .backend()
            .ok_or_else(|| "Native fixture evaluation is unavailable".to_string())?;
        backend.request_fixture(session.document(), stamp, &request)?;
        self.fixtures.requested = Some((stamp, request));
        Ok(())
    }
    /// The current result for the selected setup, if built for the session's
    /// revision.
    pub fn fixture_outcome(&self, session: &Session) -> Option<&Result<FixtureOutcome, String>> {
        let (stamp, request, result) = self.fixtures.current.as_ref()?;
        (stamp.document == session.document().id()
            && stamp.revision == session.revision()
            && Some(request.setup) == self.fixtures.setup)
            .then_some(result)
    }
    /// Keep the selected setup's report current, accept replies for the
    /// current request only, and finish a waiting solve or plan.
    pub fn tick_fixtures(&mut self, session: &mut Session) {
        let mut replies = vec![];
        if let Some(backend) = self.feed.backend() {
            while let Some(reply) = backend.poll_fixture() {
                replies.push(reply);
            }
        }
        for reply in replies {
            if self
                .fixtures
                .requested
                .as_ref()
                .is_some_and(|(s, r)| *s == reply.stamp && *r == reply.request)
            {
                self.fixtures.requested = None;
                self.fixtures.current = Some((reply.stamp, reply.request, reply.result));
            }
        }
        if let Some(pending) = self.fixtures.pending
            && let Some((stamp, request, result)) = self.fixtures.current.clone()
            && self.fixtures.requested.is_none()
        {
            let wanted = match pending {
                Pending::Solve => request.solve,
                Pending::Plan { .. } => request.plan.is_some(),
            };
            if wanted && stamp.revision == session.revision() {
                self.fixtures.pending = None;
                let done =
                    result.and_then(|outcome| self.finish_fixture(session, pending, outcome));
                match done {
                    Ok(notice) => {
                        self.fixtures.notice = Some(notice);
                        self.fixtures.error = None;
                    }
                    Err(error) => self.fixtures.error = Some(error),
                }
            } else if stamp.revision != session.revision() {
                self.fixtures.pending = None;
                self.fixtures.error =
                    Some("The model changed before the result arrived; try again".into());
            }
        }
        // The report of the selected saved setup follows every revision.
        if self.fixtures.open
            && self.fixtures.pending.is_none()
            && self.fixtures.requested.is_none()
            && let Some(setup) = self.fixtures.setup
            && session.document().get(setup).is_some()
            && self.fixture_outcome(session).is_none()
            && self.has_backend_factory()
            && let Err(error) = self.request_fixture(
                session,
                FixtureRequest {
                    setup,
                    solve: false,
                    plan: None,
                },
            )
        {
            self.fixtures.error = Some(error);
        }
    }
    fn finish_fixture(
        &mut self,
        session: &mut Session,
        pending: Pending,
        outcome: FixtureOutcome,
    ) -> Result<String, String> {
        match pending {
            Pending::Solve => {
                let fixtures = outcome.solved.ok_or("The solver returned no fixtures")?;
                let mut setup = self
                    .fixtures
                    .setup_form
                    .clone()
                    .ok_or("The setup is missing")?;
                let added = fixtures.len().saturating_sub(setup.fixtures.len());
                setup.fixtures = fixtures;
                self.fixtures.setup_form = Some(setup);
                self.save_fixture_setup(session, Channel::Ui)?;
                Ok(format!(
                    "{added} fixture(s) auto-placed; {} contact(s) still missing · one Undo step",
                    outcome.missing_contacts
                ))
            }
            Pending::Plan { page } => {
                let plan = outcome.plan.ok_or("The plan was not built")?;
                if self.selected != Some(page) {
                    return Err("The page changed before the plan was built; place it again".into());
                }
                let setup = self.fixtures.setup.ok_or("The setup is missing")?;
                let count = plan.len();
                self.commit_page(session, Channel::Ui, |page| {
                    page.annotations
                        .retain(|a| !model::is_fixture_plan_annotation(setup, a.id));
                    page.annotations.extend(plan);
                    Ok(())
                })?;
                Ok(format!(
                    "Fixture plan placed ({count} items) · one Undo step"
                ))
            }
        }
    }

    /// The fixture-table section of the Drawings inspector.
    pub(super) fn fixture_inspector(&mut self, ui: &mut egui::Ui, session: &mut Session) {
        ui.separator();
        let response =
            egui::CollapsingHeader::new(crate::localization::text("Fixture table (optional)"))
                .id_salt("drawing-fixture-table")
                .default_open(self.fixtures.open)
                .show(ui, |ui| self.fixture_controls(ui, session));
        self.fixtures.open = response.body_returned.is_some();
    }
    fn fixture_controls(&mut self, ui: &mut egui::Ui, session: &mut Session) {
        ui.small(SETUP_GUIDANCE);
        let document = session.document();
        let setups: Vec<(EntityId, String)> = model::fixture_setups(document)
            .map(|e| (e.id, e.name.clone()))
            .collect();
        let frames: Vec<(EntityId, String)> = model::frames(document)
            .map(|e| (e.id, e.name.clone()))
            .collect();
        let mut result: Option<Result<String, String>> = None;
        let current = self.fixtures.setup;
        egui::ComboBox::from_id_salt("fixture-setup-choice")
            .selected_text(
                setups
                    .iter()
                    .find(|(id, _)| Some(*id) == current)
                    .map_or("New setup", |(_, n)| n.as_str()),
            )
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(current.is_none(), crate::localization::text("New setup"))
                    .clicked()
                {
                    result = Some(
                        self.select_fixture_setup(session, None)
                            .map(|_| String::new()),
                    );
                }
                for (id, name) in &setups {
                    if ui.selectable_label(current == Some(*id), name).clicked() {
                        result = Some(
                            self.select_fixture_setup(session, Some(*id))
                                .map(|_| String::new()),
                        );
                    }
                }
            });
        // Table grid and inventory.
        ui.label(crate::localization::text("Table"));
        let f = &mut self.fixtures;
        ui.text_edit_singleline(&mut f.table_name);
        let g = &mut f.table_form.grid;
        ui.horizontal_wrapped(|ui| {
            ui.label(crate::localization::text("Pitch x/y mm"));
            ui.add(egui::DragValue::new(&mut g.pitch_mm[0]).speed(1.));
            ui.add(egui::DragValue::new(&mut g.pitch_mm[1]).speed(1.));
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(crate::localization::text("Hole Ø mm"));
            ui.add(egui::DragValue::new(&mut g.hole_diameter_mm).speed(0.5));
            ui.label(crate::localization::text("Holes x/y"));
            ui.add(egui::DragValue::new(&mut g.holes[0]).range(1..=1000));
            ui.add(egui::DragValue::new(&mut g.holes[1]).range(1..=1000));
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(crate::localization::text("First hole x/y mm"));
            ui.add(egui::DragValue::new(&mut g.first_hole_mm[0]).speed(1.));
            ui.add(egui::DragValue::new(&mut g.first_hole_mm[1]).speed(1.));
        });
        for kind in &mut f.table_form.fixtures {
            ui.horizontal_wrapped(|ui| {
                ui.add(egui::TextEdit::singleline(&mut kind.name).desired_width(110.));
                match &mut kind.kind {
                    FixtureKind::RoundPeg { outer_diameter_mm } => {
                        ui.label("Ø");
                        ui.add(egui::DragValue::new(outer_diameter_mm).speed(0.5));
                    }
                    FixtureKind::RectangularPeg { holes, size_mm } => {
                        ui.label(crate::localization::text("holes"));
                        ui.add(egui::DragValue::new(&mut holes[0]).range(1..=20));
                        ui.add(egui::DragValue::new(&mut holes[1]).range(1..=20));
                        ui.label(crate::localization::text("size"));
                        ui.add(egui::DragValue::new(&mut size_mm[0]).speed(1.));
                        ui.add(egui::DragValue::new(&mut size_mm[1]).speed(1.));
                    }
                    FixtureKind::Spacer {
                        thickness_mm,
                        length_mm,
                    } => {
                        ui.label(crate::localization::text("thick"));
                        ui.add(egui::DragValue::new(thickness_mm).speed(0.5));
                        ui.label(crate::localization::text("long"));
                        ui.add(egui::DragValue::new(length_mm).speed(1.));
                    }
                }
                ui.label("h");
                ui.add(egui::DragValue::new(&mut kind.height_mm).speed(1.));
                ui.label(crate::localization::text("qty"));
                ui.add(egui::DragValue::new(&mut kind.quantity).range(0..=1024));
            });
        }
        if ui.button(crate::localization::text("Save table")).clicked() {
            result = Some(self.save_fixture_table(session, Channel::Ui));
        }
        // Setup: the frame and how it lies on the table.
        ui.separator();
        ui.label(crate::localization::text("Setup"));
        if self.fixtures.setup_form.is_none() {
            if frames.is_empty() {
                ui.small(crate::localization::text(
                    "Draw a weldment frame in Model to place it on the table.",
                ));
            }
            for (id, name) in &frames {
                if ui
                    .add_enabled(
                        self.fixtures.table.is_some(),
                        egui::Button::new(crate::localization::localized_format!(
                            "Place {name}",
                            "{name} platzieren"
                        )),
                    )
                    .clicked()
                {
                    result = Some(self.new_fixture_setup(*id).map(|_| String::new()));
                }
            }
        }
        let names: Vec<String> = self
            .fixtures
            .table_form
            .fixtures
            .iter()
            .map(|k| k.name.clone())
            .collect();
        let f = &mut self.fixtures;
        let mut remove = None;
        if let Some(setup) = &mut f.setup_form {
            ui.text_edit_singleline(&mut f.setup_name);
            let p = &mut setup.placement;
            ui.horizontal_wrapped(|ui| {
                ui.label(crate::localization::text("Position x/y mm"));
                ui.add(egui::DragValue::new(&mut p.position_mm[0]).speed(1.));
                ui.add(egui::DragValue::new(&mut p.position_mm[1]).speed(1.));
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(crate::localization::text("Rotation °"));
                ui.add(egui::DragValue::new(&mut p.rotation_deg).speed(1.));
                ui.checkbox(&mut p.flip, crate::localization::text("Turn over"));
                ui.label(crate::localization::text("Lift mm"));
                ui.add(
                    egui::DragValue::new(&mut p.lift_mm)
                        .speed(1.)
                        .range(0.0..=10_000.0),
                );
            });
            for (i, fixture) in setup.fixtures.iter_mut().enumerate() {
                ui.horizontal_wrapped(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut fixture.mark).desired_width(32.));
                    match &mut fixture.position {
                        FixturePosition::Hole { hole, .. } => {
                            ui.label(crate::localization::text("hole"));
                            ui.add(egui::DragValue::new(&mut hole[0]));
                            ui.add(egui::DragValue::new(&mut hole[1]));
                        }
                        FixturePosition::Free {
                            center_mm,
                            angle_deg,
                        } => {
                            ui.label(crate::localization::text("at"));
                            ui.add(egui::DragValue::new(&mut center_mm[0]).speed(1.));
                            ui.add(egui::DragValue::new(&mut center_mm[1]).speed(1.));
                            ui.add(egui::DragValue::new(angle_deg).speed(1.));
                        }
                    }
                    ui.add(
                        egui::TextEdit::singleline(&mut fixture.notes)
                            .desired_width(90.)
                            .hint_text(crate::localization::text("notes")),
                    );
                    if crate::icons::compact_button(
                        ui,
                        Icon::Trash,
                        crate::localization::text("Remove fixture"),
                    )
                    .clicked()
                    {
                        remove = Some(i);
                    }
                });
            }
            if let Some(i) = remove {
                setup.fixtures.remove(i);
            }
            ui.horizontal_wrapped(|ui| {
                egui::ComboBox::from_id_salt("fixture-new-kind")
                    .selected_text(names.get(f.new_kind).cloned().unwrap_or_default())
                    .show_ui(ui, |ui| {
                        for (i, n) in names.iter().enumerate() {
                            ui.selectable_value(&mut f.new_kind, i, n);
                        }
                    });
                ui.label(crate::localization::text("hole"));
                ui.add(egui::DragValue::new(&mut f.new_hole[0]));
                ui.add(egui::DragValue::new(&mut f.new_hole[1]));
                ui.checkbox(&mut f.new_turn, "⟂");
            });
        }
        if self.fixtures.setup_form.is_some() {
            ui.horizontal_wrapped(|ui| {
                if ui.button(crate::localization::text("Add fixture")).clicked() {
                    result = Some(self.add_fixture());
                }
                if ui.button(crate::localization::text("Save setup")).clicked() {
                    result = Some(self.save_fixture_setup(session, Channel::Ui));
                }
                if ui
                    .add_enabled(self.fixtures.setup.is_some(), egui::Button::new(crate::localization::text("Auto-place")))
                    .on_hover_text(crate::localization::text("Native solver: two contacts per member, widest spread, least gap, fewest fixtures; the frame stays where it is"))
                    .clicked()
                {
                    result = Some(self.auto_place_fixtures(session));
                }
            });
        }
        // Report and plan.
        match self.fixture_outcome(session) {
            Some(Ok(o)) => {
                ui.small(crate::localization::localized_format!("{} members · {} welds · {} contact(s) missing for two per member · spread {:.3} · gap {:.2} mm · {} fixtures", "{} Rahmenelemente · {} Schweißnähte · {} Kontakte fehlen für zwei je Element · Spreizung {:.3} · Spalt {:.2} mm · {} Spannelemente",
                    o.members, o.welds, o.missing_contacts, o.total_spread, o.total_gap_mm, o.fixtures_used
                ));
                for line in &o.fixtures {
                    ui.small(line);
                }
                for finding in &o.findings {
                    ui.colored_label(egui::Color32::LIGHT_YELLOW, finding);
                }
            }
            Some(Err(error)) => {
                ui.colored_label(
                    egui::Color32::LIGHT_RED,
                    crate::localization::feedback(error),
                );
            }
            None if self.fixtures.setup.is_some() => {
                ui.small(crate::localization::text("Evaluating the setup…"));
            }
            None => {}
        }
        if self.fixtures.setup.is_some() && self.selected.is_some() {
            let p = &mut self.fixtures.plan;
            ui.horizontal_wrapped(|ui| {
                ui.label(crate::localization::text("Plan origin mm"));
                ui.add(egui::DragValue::new(&mut p.origin_mm[0]).speed(1.));
                ui.add(egui::DragValue::new(&mut p.origin_mm[1]).speed(1.));
                ui.label(crate::localization::text("scale"));
                ui.add(
                    egui::DragValue::new(&mut p.scale)
                        .speed(0.005)
                        .range(0.001..=10.0),
                );
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(crate::localization::text("Table at mm"));
                ui.add(egui::DragValue::new(&mut p.table_mm[0]).speed(1.));
                ui.add(egui::DragValue::new(&mut p.table_mm[1]).speed(1.));
            });
            if ui
                .add_enabled(!self.dirty(), egui::Button::new(crate::localization::text("Place fixture plan")))
                .on_hover_text(crate::localization::text("Table, fixtures with IDs, weld positions with sequence steps and the location tables on this page; replaces this setup's earlier plan"))
                .clicked()
            {
                result = Some(self.place_fixture_plan(session));
            }
        }
        match result {
            Some(Ok(notice)) if !notice.is_empty() => {
                self.fixtures.notice = Some(notice);
                self.fixtures.error = None;
            }
            Some(Err(error)) => self.fixtures.error = Some(error),
            _ => {}
        }
        if let Some(error) = &self.fixtures.error {
            ui.colored_label(
                egui::Color32::LIGHT_RED,
                crate::localization::feedback(error),
            );
        } else if let Some(notice) = &self.fixtures.notice {
            ui.small(notice);
        }
    }
}

#[cfg(test)]
#[path = "fixture_tests.rs"]
mod tests;
