//! Collect the native outputs of one immutable project snapshot.
use super::*;
use multicad_core::{document::Mutation, drawings};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io,
};
use tempfile::NamedTempFile;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

fn io_error(error: impl std::fmt::Display) -> ExportError {
    failure(ErrorKind::Io, None, error)
}

fn unique_token(taken: &mut BTreeSet<String>, name: &str) -> String {
    let token: String = filename_token(name).chars().take(100).collect();
    if taken.insert(token.to_ascii_lowercase()) {
        return token;
    }
    for suffix in 2.. {
        let candidate = format!("{token}-{suffix}");
        if taken.insert(candidate.to_ascii_lowercase()) {
            return candidate;
        }
    }
    unreachable!("finite project cannot exhaust archive names")
}

fn add_file(zip: &mut ZipWriter<&mut File>, path: &Path, name: &str) -> Result<(), ExportError> {
    let mut file = File::open(path).map_err(io_error)?;
    zip.start_file(
        name,
        SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .large_file(file.metadata().map_err(io_error)?.len() >= u64::from(u32::MAX)),
    )
    .map_err(io_error)?;
    io::copy(&mut file, zip).map_err(io_error)?;
    Ok(())
}

fn context(mut error: ExportError, kind: &str, name: &str) -> ExportError {
    error.message = format!("{kind} “{name}”: {}", error.message);
    error
}

struct JobSource<'a> {
    document: &'a Document,
    revision: u64,
    actor: &'a Actor,
    interrupt: Option<&'a dyn Fn() -> bool>,
}

impl GeometryExporter<'_> {
    pub(super) fn archive(
        &mut self,
        document: &Document,
        revision: u64,
        path: &Path,
        actor: &Actor,
        interrupt: Option<&dyn Fn() -> bool>,
    ) -> Result<ArchiveReceipt, ExportError> {
        validate_actor(actor)?;
        checkpoint(interrupt)?;
        if !path.is_absolute()
            || !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
        {
            return Err(failure(
                ErrorKind::Invalid,
                None,
                "Choose an absolute .zip destination",
            ));
        }
        match fs::symlink_metadata(path) {
            Ok(_) => {
                return Err(io_error(
                    "A file already exists at that ZIP destination. Choose a new filename.",
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(io_error(error)),
        }
        let directory = path.parent().expect("absolute path with .zip filename");
        let mut staged = NamedTempFile::new_in(directory).map_err(io_error)?;
        let mut zip = ZipWriter::new(staged.as_file_mut());
        let source = JobSource {
            document,
            revision,
            actor,
            interrupt,
        };
        let mut files = 0;
        let mut taken = BTreeSet::new();
        for id in sets(document) {
            let name = &document.get(id).expect("export set from document").name;
            let folder = format!("Exports/{}", unique_token(&mut taken, name));
            files += self
                .archive_set(&source, id, &folder, false, &mut zip)
                .map_err(|error| context(error, "Export set", name))?;
        }
        taken.clear();
        for id in drawings::books(document) {
            checkpoint(interrupt)?;
            let name = &document.get(id).expect("drawing from document").name;
            let book = drawings::read(document, id)?;
            if book.pages.is_empty() {
                continue;
            }
            let stem = format!("Drawings/{}", unique_token(&mut taken, name));
            let set = EntityId::new();
            let definition = SetDefinition {
                pages: Pages::Selected {
                    pages: book
                        .pages
                        .iter()
                        .map(|page| PageRef {
                            book: id,
                            page: page.id,
                        })
                        .collect(),
                },
                recipes: vec![Recipe {
                    id: EntityId::new(),
                    name: "Drawing PDF".into(),
                    output: RecipeOutput::Pdf,
                }],
                ..Default::default()
            };
            let entity = definition.entity(set, "Drawing PDF")?;
            let overlay = document.edited(&[Mutation::Insert(entity)])?;
            let drawing = JobSource {
                document: &overlay,
                ..source
            };
            files += self
                .archive_set(&drawing, set, &stem, true, &mut zip)
                .map_err(|error| context(error, "Drawing", name))?;
        }
        taken.clear();
        for id in print_plates(document) {
            let name = &document.get(id).expect("print plate from document").name;
            let stem = unique_token(&mut taken, name);
            files += self
                .archive_plate(&source, id, &stem, &mut zip)
                .map_err(|error| context(error, "Print plate", name))?;
        }
        if files == 0 {
            return Err(failure(
                ErrorKind::Empty,
                None,
                "The project has no defined exports or drawing sheets",
            ));
        }
        zip.finish()
            .map_err(io_error)?
            .sync_all()
            .map_err(io_error)?;
        checkpoint(interrupt)?;
        staged.persist_noclobber(path).map_err(io_error)?;
        Ok(ArchiveReceipt {
            path: path.into(),
            files,
        })
    }

    fn archive_set(
        &mut self,
        source: &JobSource<'_>,
        id: EntityId,
        stem: &str,
        drawing: bool,
        zip: &mut ZipWriter<&mut File>,
    ) -> Result<usize, ExportError> {
        checkpoint(source.interrupt)?;
        let preview = self.preview(
            source.document,
            source.revision,
            id,
            source.actor,
            source.interrupt,
        )?;
        if let Some(report) = preview
            .recipes
            .iter()
            .find(|r| r.status != RecipeStatus::Ready)
        {
            let reason = match &report.status {
                RecipeStatus::Ready => unreachable!("selected a recipe that is not ready"),
                RecipeStatus::Empty => "No matching output".into(),
                RecipeStatus::Unsupported(reason) => reason.clone(),
            };
            let name = preview
                .selection
                .recipes
                .iter()
                .find(|r| r.id == report.recipe)
                .map_or("Recipe", |r| r.name.as_str());
            return Err(failure(
                ErrorKind::Invalid,
                Some(id),
                format!("{name}: {reason}"),
            ));
        }
        let folder = tempfile::tempdir().map_err(io_error)?;
        let receipt = self.run(
            source.document,
            source.revision,
            &preview.key,
            folder.path(),
            source.actor,
            source.interrupt,
        )?;
        if drawing && receipt.files.len() != 1 {
            return Err(failure(
                ErrorKind::Invalid,
                Some(id),
                "Drawing export did not produce one PDF",
            ));
        }
        for written in &receipt.files {
            checkpoint(source.interrupt)?;
            let filename = &written.artifact.output.filename;
            let name = if drawing {
                format!("{stem}.pdf")
            } else {
                format!("{stem}/{filename}")
            };
            add_file(zip, &Path::new(&receipt.directory).join(filename), &name)?;
        }
        Ok(receipt.files.len())
    }

    fn archive_plate(
        &self,
        source: &JobSource<'_>,
        id: EntityId,
        stem: &str,
        zip: &mut ZipWriter<&mut File>,
    ) -> Result<usize, ExportError> {
        checkpoint(source.interrupt)?;
        let plate = read_print_plate(source.document, id)?;
        let preview = self.print_plate_preview(
            source.document,
            source.revision,
            &plate,
            source.actor,
            source.interrupt,
        )?;
        if !preview.can_write() {
            return Err(failure(
                ErrorKind::Invalid,
                Some(id),
                preview
                    .blocked
                    .unwrap_or_else(|| "No printable parts".into()),
            ));
        }
        let folder = tempfile::tempdir().map_err(io_error)?;
        let receipt = self.write_print_plate(
            source.document,
            source.revision,
            &plate,
            &preview.key,
            &folder.path().join(format!("{stem}.3mf")),
            source.actor,
            source.interrupt,
        )?;
        for written in &receipt.files {
            checkpoint(source.interrupt)?;
            let path = Path::new(&written.path);
            let filename = path
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or_else(|| io_error("The print output name is invalid"))?;
            add_file(zip, path, &format!("Print plates/{stem}/{filename}"))?;
        }
        Ok(receipt.files.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multicad_core::{
        commands::{Channel, Session},
        model::{self, PrimitiveParameters, PrimitiveRequest, length},
    };
    use std::{
        io::Read,
        time::{Duration, Instant},
    };

    fn drawing(name: &str, count: usize) -> Mutation {
        Mutation::Insert(
            drawings::DrawingBook {
                pages: (1..=count)
                    .map(|page| drawings::Page::new(format!("A{page}")))
                    .collect(),
            }
            .entity(name)
            .unwrap(),
        )
    }

    fn fixture() -> (Document, PartRef) {
        let actor = Actor::local(Channel::Ui);
        let mut session = Session::new(Document::new("Export test").unwrap()).unwrap();
        let request = PrimitiveRequest::new(
            "Block",
            PrimitiveParameters::Box {
                size: [length(20.), length(12.), length(8.)],
                frame: Default::default(),
            },
        );
        let prepared = model::prepare_primitive(&session, 0, actor, &request).unwrap();
        let part = request.body;
        session.commit(prepared.prepared).unwrap();
        let document = session.document().clone();
        (
            document,
            PartRef {
                part,
                occurrence_path: vec![],
                root_assembly: None,
            },
        )
    }

    fn with_plate(document: Document, name: &str, plate: PrintPlateDefinition) -> Document {
        let session = Session::new(document).unwrap();
        prepare_print_plate(
            &session,
            0,
            Actor::local(Channel::Ui),
            EntityId::new(),
            name,
            &plate,
        )
        .unwrap()
        .document()
        .clone()
    }

    fn collect(document: &Document, destination: &Path) -> Result<ArchiveReceipt, ExportError> {
        let service =
            ExportWorker::with_geometry_backend(Exporter::default(), GeometryBackend::Rust)
                .unwrap();
        let actor = Actor::local(Channel::Ui);
        let id = service
            .archive(document, 3, destination, actor.clone())
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if let Some(reply) = service.poll() {
                assert_eq!(
                    (reply.id, reply.document, reply.revision, reply.actor),
                    (id, document.id(), 3, actor)
                );
                let ExportResult::Archive(result) = reply.result else {
                    panic!("expected an archive receipt")
                };
                return result;
            }
            assert!(Instant::now() < deadline, "archive did not finish");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn export_archive_contains_all_sets_print_plates_and_drawing_sheets() {
        let (source, part) = fixture();
        let document = source
            .edited(&[
                Mutation::Insert(
                    SetDefinition::default()
                        .entity(EntityId::new(), "Hardware")
                        .unwrap(),
                ),
                Mutation::Insert(
                    SetDefinition::default()
                        .entity(EntityId::new(), "hardware")
                        .unwrap(),
                ),
                drawing("Workshop", 2),
                drawing("WORKSHOP", 1),
            ])
            .unwrap();
        let document = with_plate(
            document,
            "Prototype",
            PrintPlateDefinition {
                placements: vec![PrintPlatePlacement {
                    source: part,
                    position_mm: [10., 10.],
                    rotation_deg: [0.; 3],
                }],
                ..Default::default()
            },
        );
        let before = document.clone();
        let root = tempfile::tempdir().unwrap();
        let destination = root.path().join("outputs.zip");
        let receipt = collect(&document, &destination).unwrap();
        assert_eq!(
            receipt,
            ArchiveReceipt {
                path: destination.clone(),
                files: 5
            }
        );
        let mut zip = zip::ZipArchive::new(File::open(&destination).unwrap()).unwrap();
        let mut pages = Vec::new();
        let mut paths = BTreeSet::new();
        for index in 0..zip.len() {
            let mut item = zip.by_index(index).unwrap();
            let name = item.name().to_owned();
            let mut content = Vec::new();
            item.read_to_end(&mut content).unwrap();
            assert!(paths.insert(name.to_ascii_lowercase()));
            if name.starts_with("Drawings/") {
                assert!(name.ends_with(".pdf") && content.starts_with(b"%PDF-"));
                pages.push(
                    String::from_utf8_lossy(&content)
                        .matches("/Type /Page ")
                        .count(),
                );
            } else if name.starts_with("Print plates/Prototype/") {
                assert!(name.ends_with(".3mf") && content.starts_with(b"PK"));
            } else {
                assert!(name.starts_with("Exports/") && name.ends_with(".step"));
                assert!(content.starts_with(b"ISO-10303-21;"));
            }
        }
        pages.sort();
        assert_eq!(pages, [1, 2]);
        assert_eq!(document, before);
        assert_eq!(root.path().read_dir().unwrap().count(), 1);
        let original = fs::read(&destination).unwrap();
        assert!(collect(&document, &destination).is_err());
        assert_eq!(fs::read(destination).unwrap(), original);
    }

    #[test]
    fn export_archive_removes_staging_when_a_later_output_fails() {
        let (source, _) = fixture();
        let document = source.edited(&[drawing("Workshop", 1)]).unwrap();
        let document = with_plate(document, "Empty plate", PrintPlateDefinition::default());
        let root = tempfile::tempdir().unwrap();
        let destination = root.path().join("outputs.zip");
        let error = collect(&document, &destination).unwrap_err();
        assert!(error.message.contains("Empty plate"), "{error}");
        assert_eq!(root.path().read_dir().unwrap().count(), 0);
    }
}
