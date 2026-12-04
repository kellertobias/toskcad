//! Shared outline and rectangle inputs for solid panel and sheet stock.
use super::{
    PlacementViewport,
    dimension::DimensionField,
    primitive::{PrimitiveViewportResult, pose::PoseGizmo},
};
use crate::egui;
use multicad_core::{
    commands::Session,
    constraint_sketch::Dimension,
    document::{Document, EntityId},
    model::{
        PanelPlane, PanelSource, PrimitiveFrame, ProfileSource, RigidPose, SheetBase, SheetFrame,
        length,
    },
    parameters::Unit,
};

#[derive(Clone, Copy)]
pub(crate) enum FlatPanelTool {
    WoodPanel,
    MetalSheet,
}

pub(crate) struct FlatPanelProfile {
    pub source: ProfileSource,
    pub frame: SheetFrame,
    pub fill: Option<crate::sketch_region_fill::RegionFill>,
}

pub(super) struct FlatPanelGuide {
    frame: SheetFrame,
    fill: Option<crate::sketch_region_fill::RegionFill>,
}

impl FlatPanelProfile {
    pub(super) fn into_parts(self) -> (ProfileSource, FlatPanelGuide) {
        (
            self.source,
            FlatPanelGuide {
                frame: self.frame,
                fill: self.fill,
            },
        )
    }
}

impl FlatPanelGuide {
    pub(super) fn place(
        &self,
        ui: &mut egui::Ui,
        session: &Session,
        view: &PlacementViewport<'_>,
        gizmo: &mut PoseGizmo,
        placement: &mut Option<RigidPose>,
        guide: bool,
    ) -> Result<PrimitiveViewportResult, String> {
        let placed = self
            .frame
            .placed(placement.unwrap_or_default())
            .map_err(|error| error.to_string())?;
        let frame = PrimitiveFrame {
            origin: placed.origin.map(length),
            u: placed.u,
            v: placed.v,
        };
        let gesture = gizmo.show_with_help(
            ui,
            view,
            &frame,
            session.parameters(),
            "Drag to place the panel outline",
        )?;
        let mut result = PrimitiveViewportResult {
            input_owned: gesture.input_owned,
            released: gesture.released,
            ..Default::default()
        };
        if let Some(frame) = gesture.changed {
            let pose = outline_pose(self.frame, frame, session)?;
            result.changed = *placement != pose;
            *placement = pose;
        }
        if (guide || result.changed || gizmo.active())
            && let Some(fill) = &self.fill
        {
            let frame = self
                .frame
                .placed(placement.unwrap_or_default())
                .map_err(|error| error.to_string())?;
            fill.paint(
                &ui.painter().with_clip_rect(view.rect),
                view.camera,
                view.rect,
                multicad_core::sketch::Frame {
                    origin: frame.origin,
                    u: frame.u,
                    v: frame.v,
                    n: frame.normal(),
                },
                false,
            );
        }
        Ok(result)
    }
}

pub(super) fn outline_pose(
    base: SheetFrame,
    changed: PrimitiveFrame,
    session: &Session,
) -> Result<Option<RigidPose>, String> {
    let [x, y, z] = changed.origin;
    let mm = |value: Dimension| value.value_in(Unit::Millimeter, Some(session.parameters()));
    let target = SheetFrame {
        origin: [mm(x)?, mm(y)?, mm(z)?],
        u: changed.u,
        v: changed.v,
    };
    let pose = |frame: SheetFrame| {
        let axes = [frame.u, frame.v, frame.normal()];
        RigidPose {
            rotation: std::array::from_fn(|row| axes.map(|axis| axis[row])),
            translation_mm: frame.origin,
        }
    };
    let move_to = pose(base)
        .inverse()
        .and_then(|inverse| inverse.then(pose(target)))
        .map_err(|error| error.to_string())?;
    Ok((move_to != RigidPose::default()).then_some(move_to))
}

pub(super) struct FlatPanelRectangle {
    plane: PanelPlane,
    origin: [Dimension; 3],
    length: Dimension,
    width: Dimension,
}

impl FlatPanelRectangle {
    pub(super) fn resolve(
        document: &Document,
        plane: PanelPlane,
        origin: &[DimensionField; 3],
        length: &DimensionField,
        width: &DimensionField,
    ) -> Result<Self, String> {
        let [x, y, z] = origin;
        Ok(Self {
            plane,
            origin: [
                x.resolve(document)?,
                y.resolve(document)?,
                z.resolve(document)?,
            ],
            length: length.resolve(document)?,
            width: width.resolve(document)?,
        })
    }

    pub(super) fn panel(self, stock: EntityId) -> PanelSource {
        PanelSource::Rectangle {
            stock,
            plane: self.plane,
            origin: self.origin,
            length: self.length,
            width: self.width,
        }
    }

    pub(super) fn sheet(self) -> SheetBase {
        SheetBase::Rectangle {
            plane: self.plane,
            origin: self.origin,
            length: self.length,
            width: self.width,
        }
    }
}

pub(super) fn show_linked_outline(
    ui: &mut crate::egui::Ui,
    document: &Document,
    profile: &ProfileSource,
) {
    let name = document
        .get(profile.sketch)
        .map_or("Sketch", |entity| entity.name.as_str());
    ui.label(crate::localization::localized_format!(
        "Linked sketch: {name}",
        "Verknüpfte Skizze · {name}"
    ));
    ui.small(crate::localization::text(
        "Edit the linked sketch to change the outline.",
    ));
}
