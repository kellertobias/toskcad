use super::*;
use multicad_core::{
    document::Document,
    model::{InstanceCopySource, ModelingCopyRequest, PastedModelPart, RigidPose},
};

pub(super) struct ModelClipboard {
    marker: String,
    source: Document,
    parts: Vec<(InstanceCopySource, Option<RigidPose>)>,
}

impl Application {
    pub(super) fn handle_model_clipboard(&mut self, ctx: &egui::Context) -> bool {
        if self.mode != Mode::Model
            || self.focus_search
            || self.focus_command
            || self.text_input_was_focused
            || ctx.text_edit_focused()
            || self.shortcut_context(ctx).blocked
        {
            return false;
        }
        let copying = ctx.input(|input| input.events.contains(&egui::Event::Copy));
        if copying {
            let project = self.current();
            if project.sketch.model_selection_is_empty() {
                return false;
            }
            match project
                .sketch
                .capture_paste_parts(&project.session, &project.scene)
            {
                Ok(parts) => {
                    let count = parts.len();
                    let marker = format!("ToskCAD model parts ({})", EntityId::new());
                    let source = project.session.document().clone();
                    ctx.copy_text(marker.clone());
                    self.model_clipboard = Some(ModelClipboard {
                        marker,
                        source,
                        parts,
                    });
                    self.message = if count == 1 {
                        crate::localization::text("Copied model part").into()
                    } else {
                        crate::localization::localized_format!(
                            "Copied {} model parts",
                            "{} Modellbauteile kopiert",
                            count,
                        )
                    };
                    self.message_error = false;
                }
                Err(why) => {
                    self.message = why;
                    self.message_error = true;
                }
            }
            ctx.input_mut(|input| input.events.retain(|event| *event != egui::Event::Copy));
            ctx.request_repaint();
            return true;
        }
        let Some(clipboard) = &self.model_clipboard else {
            return false;
        };
        let recognized = |event: &egui::Event| matches!(event, egui::Event::Paste(value) if value == &clipboard.marker);
        if !ctx.input_mut(|input| {
            let count = input.events.len();
            input.events.retain(|event| !recognized(event));
            count != input.events.len()
        }) {
            return false;
        }
        let source = clipboard.source.clone();
        let parts = clipboard
            .parts
            .iter()
            .map(|(part, pose)| {
                let mut request = ModelingCopyRequest::new(part.clone(), Default::default());
                let id = match part {
                    InstanceCopySource::Part { source } => source.body,
                    InstanceCopySource::Instance { instance } => *instance,
                };
                if let Some(entity) = source.get(id) {
                    let name = &entity.name[..entity.name.floor_char_boundary(995)];
                    request.name = format!("{name} copy");
                }
                PastedModelPart {
                    request,
                    occurrence_pose: *pose,
                }
            })
            .collect::<std::sync::Arc<[_]>>();
        let project = self.current_mut();
        match project.sketch.begin_paste_model_parts(
            &project.session,
            &project.resources,
            source,
            parts,
        ) {
            Ok(()) => {
                self.message = crate::localization::text("Checking pasted parts").into();
                self.message_error = false;
            }
            Err(why) => {
                self.message = why;
                self.message_error = true;
            }
        }
        ctx.request_repaint();
        true
    }
}
