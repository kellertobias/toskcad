use super::*;
use std::path::PathBuf;

pub(super) struct Job {
    pub(super) id: EntityId,
    document: EntityId,
    revision: u64,
    actor: Actor,
    path: PathBuf,
}

impl ExportWorkspace {
    pub(crate) fn archive_pending(&self) -> bool {
        self.archive.is_some()
    }

    pub(crate) fn has_archive_outputs(document: &Document) -> bool {
        sets(document).next().is_some()
            || print_plates(document).next().is_some()
            || multicad_core::drawings::books(document).next().is_some()
    }

    pub(crate) fn start_archive(&mut self, session: &Session, path: &Path) -> Result<(), String> {
        if self.pending() || self.dirty() {
            return Err("Finish the current export or apply its settings first".into());
        }
        let document = session.document();
        if !Self::has_archive_outputs(document) {
            return Err("Add a saved export or drawing first".into());
        }
        let actor = Actor::local(Channel::Ui);
        let backend = self
            .backend
            .as_mut()
            .ok_or("Native ZIP export is unavailable")?;
        let revision = session.revision();
        let id = backend
            .archive(document, revision, path, actor.clone())
            .map_err(|error| error.to_string())?;
        self.archive = Some(Job {
            id,
            document: document.id(),
            revision,
            actor,
            path: path.into(),
        });
        Ok(())
    }

    pub(super) fn accept_archive(&mut self, reply: ExportReply) {
        let job = self.archive.take().expect("owned archive reply");
        let wrong_reply = "ZIP export result did not match the accepted request";
        let (message, error) = if reply.document != job.document
            || reply.revision != job.revision
            || reply.actor != job.actor
        {
            (wrong_reply.into(), true)
        } else {
            match reply.result {
                ExportResult::Archive(Ok(receipt))
                    if receipt.path == job.path && receipt.files > 0 =>
                {
                    let path = receipt.path.display();
                    let message = if receipt.files == 1 {
                        crate::localization::localized_format!(
                            "Exported 1 file · {path}",
                            "1 Datei exportiert · {path}"
                        )
                    } else {
                        let files = receipt.files;
                        crate::localization::localized_format!(
                            "Exported {files} files · {path}",
                            "{files} Dateien exportiert · {path}"
                        )
                    };
                    (message, false)
                }
                ExportResult::Archive(Err(error)) => (error.to_string(), true),
                _ => (wrong_reply.into(), true),
            }
        };
        let directory = if error {
            None
        } else {
            job.path.parent().map(|path| path.display().to_string())
        };
        self.remember(reply.id, message.clone(), directory);
        self.notice = Some((message, error));
    }
}
