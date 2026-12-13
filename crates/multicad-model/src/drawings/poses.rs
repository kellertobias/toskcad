//! A drawing pose is an isolated evaluation of the same transaction used by
//! Simulation. Keep at most one extra native model alive, even for large books.
use super::*;
use multicad_core::{
    commands::{Actor, Channel, Prepared, Session},
    model::prepare_apply_pose,
    project_file::ContentHash,
};

#[derive(Default)]
pub(super) struct PoseCache {
    last: Option<(EntityId, Prepared, Model)>,
}

impl PoseCache {
    pub(super) fn resolve(
        &mut self,
        source: &Model,
        document: &Document,
        revision: u64,
        pose: EntityId,
    ) -> Result<(&Document, &Model), ModelError> {
        if self.last.as_ref().is_none_or(|(id, ..)| *id != pose) {
            self.last = None;
            let stamp = source.snapshot().stamp;
            if stamp.document != document.id()
                || stamp.revision != revision
                || stamp.source_hash
                    != ContentHash::document(document).map_err(|e| error(Some(pose), e))?
            {
                return Err(error(
                    Some(pose),
                    "Native model is stale for drawing generation",
                ));
            }
            let session = Session::new(document.clone()).map_err(|e| error(Some(pose), e))?;
            let candidate = prepare_apply_pose(
                &session,
                session.revision(),
                Actor::local(Channel::Ui),
                pose,
            )
            .map_err(|e| error(Some(pose), format!("Cannot show this saved pose: {e}")))?
            .prepared;
            let model = crate::Compiler {
                policy: source.policy,
                omit_display: true,
                ..Default::default()
            }
            .compile_with_backend(
                candidate.document(),
                revision,
                source.backend,
                None,
            )?;
            self.last = Some((pose, candidate, model));
        }
        let (_, candidate, model) = self.last.as_ref().expect("prepared drawing pose");
        Ok((candidate.document(), model))
    }
}
