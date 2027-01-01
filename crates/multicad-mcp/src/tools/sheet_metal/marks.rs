use super::*;
use crate::tools::output;
use model::{EtchSide, SheetEtching, SheetWeld, WeldEdge};

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Seam {
    Start,
    End,
    Tip,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Weld {
    flange: usize,
    seam: Seam,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Side {
    Front,
    Back,
}
impl From<Side> for EtchSide {
    fn from(side: Side) -> Self {
        match side {
            Side::Front => Self::Front,
            Side::Back => Self::Back,
        }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Etch {
    sketch: String,
    side: Side,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(in crate::tools) struct Marks {
    expected_revision: u64,
    feature: String,
    welds: Option<Vec<Weld>>,
    etchings: Option<Vec<Etch>>,
}

pub(super) fn settings(sheet: &SheetDefinition) -> Value {
    json!({
        "welds":sheet.welds.iter().map(|mark|json!({
            "flange":sheet.flanges.iter().position(|f|mark.matches(f)), "seam":mark.seam
        })).collect::<Vec<_>>(),
        "etchings":sheet.etchings
    })
}

pub(in crate::tools) fn set(host: &dyn Host, call: &Request, args: Marks) -> ToolResult {
    let revision = args.expected_revision;
    let feature = id(&args.feature)?;
    if args.welds.is_none() && args.etchings.is_none() {
        return Err(ToolError::invalid("Supply welds, etchings or both"));
    }
    let actor = call.actor.clone();
    let (prepared, out) = with(host, move |target| {
        revision_guard(target, revision)?;
        let session = target.session();
        let mut sheet = model::read_sheet(session.document(), feature)?;
        if let Some(welds) = args.welds {
            sheet.welds = welds
                .into_iter()
                .map(|w| {
                    let flange = sheet.flanges.get(w.flange).ok_or_else(|| {
                        ToolError::invalid("Choose a flange index from sheet_metal")
                    })?;
                    let seam = match w.seam {
                        Seam::Start => WeldEdge::Start,
                        Seam::End => WeldEdge::End,
                        Seam::Tip => WeldEdge::Tip,
                    };
                    Ok::<_, ToolError>(SheetWeld::new(flange, seam))
                })
                .collect::<Result<_, _>>()?;
        }
        if let Some(etchings) = args.etchings {
            sheet.etchings = etchings
                .into_iter()
                .map(|e| {
                    Ok::<_, ToolError>(SheetEtching {
                        sketch: id(&e.sketch)?,
                        side: e.side.into(),
                    })
                })
                .collect::<Result<_, _>>()?;
        }
        let out = json!({"feature":feature,"part":sheet.output.body,"marks":settings(&sheet)});
        let change = model::prepare_sheet_edit(session, revision, actor, feature, &sheet)?;
        Ok::<_, ToolError>((change.prepared, out))
    })??;
    finish(host, call, prepared, revision, out)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(in crate::tools) struct EtchExport {
    expected_revision: u64,
    part: String,
    side: Side,
    /// Omit for the base, otherwise the zero-based flange number.
    flange: Option<u32>,
    file_name: String,
}
pub(in crate::tools) fn export(host: &dyn Host, call: &Request, args: EtchExport) -> ToolResult {
    let part = id(&args.part)?;
    let (doc, revision, path) = output::source(
        host,
        &args.file_name,
        &["dxf"],
        Some(args.expected_revision),
    )?;
    let pattern = compile(&doc, revision, call)?.unfold(&doc, part)?;
    let face = args
        .flange
        .map_or(CutoutFace::Base, |index| CutoutFace::Flange { index });
    let side = EtchSide::from(args.side);
    let (_, _, bytes) = multicad_model::export::sheet_dxf::encode_etch_faces(&pattern)
        .map_err(ToolError::invalid)?
        .into_iter()
        .find(|(f, s, _)| (*f, *s) == (face, side))
        .ok_or_else(|| ToolError::invalid("No laser artwork on that face and side"))?;
    let path = output::publish(host, call, revision, path, &bytes)?;
    Ok(
        json!({"path":path,"revision":revision,"part":part,"face":face,"side":side,"bytes":bytes.len()}),
    )
}
