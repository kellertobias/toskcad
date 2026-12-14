//! Straight glazed curtain-wall runs. Spacing is a maximum module pitch.
//! Both ends receive a full jamb and the intervening bays share mullions.
use super::*;

pub const CURTAIN_TYPE: &str = "architecture.curtain_wall";
pub const CURTAIN_CAPABILITY: &str = "architecture.curtain_wall.1";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CurtainWall {
    pub output: BodyOutput,
    pub level: Option<EntityId>,
    pub start: [Dimension; 2],
    pub end: [Dimension; 2],
    pub offset: Dimension,
    pub top: ColumnTop,
    pub column_spacing: Dimension,
    pub row_spacing: Dimension,
    pub face_width: Dimension,
    pub frame_depth: Dimension,
    pub glass_thickness: Dimension,
}

pub struct CurtainPiece {
    pub origin: [f64; 3],
    pub size: [f64; 3],
    pub glazing: bool,
}
pub struct ResolvedCurtain {
    pub along: [f64; 3],
    pub across: [f64; 3],
    pub pieces: Vec<CurtainPiece>,
}

impl CurtainWall {
    fn inputs(&self) -> Result<Vec<Link>, DocumentError> {
        let mut dims = vec![
            &self.start[0],
            &self.start[1],
            &self.end[0],
            &self.end[1],
            &self.offset,
            &self.column_spacing,
            &self.row_spacing,
            &self.face_width,
            &self.frame_depth,
            &self.glass_thickness,
        ];
        let mut links = vec![];
        if let Some(l) = self.level {
            links.push(Link::new(l, "level"))
        }
        match &self.top {
            ColumnTop::Height(d) => dims.push(d),
            ColumnTop::Level(l) => links.push(Link::new(*l, "curtain.top")),
        }
        if self.output.body.is_nil() || links.iter().any(|l| l.target.is_nil()) {
            return Err(invalid("Missing curtain wall Part or level"));
        }
        for d in &dims {
            check_dimension(d, Unit::Millimeter)?;
        }
        links.extend(parameter_links(dims));
        Ok(links)
    }

    pub fn resolve(
        &self,
        doc: &Document,
        params: &EvaluatedParameters,
    ) -> Result<ResolvedCurtain, DocumentError> {
        self.inputs()?;
        let mm = |d| number(d, Unit::Millimeter, params);
        let elevation = |id| resolve_level(doc, params, id).map(|l| l.elevation_mm);
        let z = self.level.map(elevation).transpose()?.unwrap_or(0.) + mm(&self.offset)?;
        let height = match &self.top {
            ColumnTop::Height(h) => mm(h)?,
            ColumnTop::Level(l) => elevation(*l)? - z,
        };
        let [x, y] = [mm(&self.start[0])?, mm(&self.start[1])?];
        let (dx, dy) = (mm(&self.end[0])? - x, mm(&self.end[1])? - y);
        let span = dx.portable_hypot(dy);
        let (w, d, g) = (
            mm(&self.face_width)?,
            mm(&self.frame_depth)?,
            mm(&self.glass_thickness)?,
        );
        if w <= 0.001 || g <= 0.001 || d <= g {
            return Err(invalid(
                "Choose positive mullion and glass dimensions with glass thinner than the frame",
            ));
        }
        let grid = |length: f64, spacing: f64| -> Result<_, DocumentError> {
            if length <= 2. * w || spacing <= w {
                return Err(invalid(
                    "The run, height and grid spacing must leave room for glazing",
                ));
            }
            let count = (length / spacing).ceil() as usize;
            if count == 0 || count > 128 {
                return Err(invalid(
                    "Increase curtain wall spacing to reduce the number of bays",
                ));
            }
            let clear = (length - (count + 1) as f64 * w) / count as f64;
            if clear <= 0.001 {
                return Err(invalid("Mullions leave no clear opening for the glass"));
            }
            Ok((count, clear))
        };
        let (columns, width) = grid(span, mm(&self.column_spacing)?)?;
        let (rows, h) = grid(height, mm(&self.row_spacing)?)?;
        let count = columns + 1 + columns * (2 * rows + 1);
        if count > 128 {
            return Err(invalid(
                "A curtain run supports 128 frame and glass pieces. Increase spacing or split the run.",
            ));
        }
        let along = [dx / span, dy / span, 0.];
        let across = [-along[1], along[0], 0.];
        let mut pieces = Vec::with_capacity(count);
        let mut add = |a: f64, b: f64, length: f64, depth: f64, rise: f64, glazing: bool| {
            pieces.push(CurtainPiece {
                origin: [
                    x + along[0] * a - across[0] * depth / 2.,
                    y + along[1] * a - across[1] * depth / 2.,
                    z + b,
                ],
                size: [length, depth, rise],
                glazing,
            })
        };
        for col in 0..=columns {
            let a = col as f64 * (w + width);
            add(a, 0., w, d, height, false);
            if col < columns {
                for row in 0..=rows {
                    let b = row as f64 * (w + h);
                    add(a + w, b, width, d, w, false);
                    if row < rows {
                        add(a + w, b + w, width, g, h, true);
                    }
                }
            }
        }
        Ok(ResolvedCurtain {
            along,
            across,
            pieces,
        })
    }
}

pub fn read_curtain_wall(doc: &Document, id: EntityId) -> Result<CurtainWall, DocumentError> {
    let (wall, links): (CurtainWall, _) = feature(doc, id, CURTAIN_TYPE)?;
    check_links(&links, &wall.inputs()?)?;
    check_output(doc, id, wall.output.body)?;
    for link in links
        .iter()
        .filter(|l| matches!(l.role.as_str(), "level" | "curtain.top"))
    {
        read_level(doc, link.target)?;
    }
    Ok(wall)
}

pub fn prepare_curtain_wall(
    session: &Session,
    revision: u64,
    actor: Actor,
    existing: Option<EntityId>,
    name: &str,
    wall: &CurtainWall,
) -> Result<ModelPrepared, CommandError> {
    wall.resolve(session.document(), session.parameters())?;
    let inputs = wall.inputs()?;
    let definition = definition(CURTAIN_TYPE, wall)?;
    let body = wall.output.body;
    if let Some(feature) = existing {
        if read_curtain_wall(session.document(), feature)?.output != wall.output {
            return Err(error("A curtain wall edit keeps its Part"));
        }
        edit(
            session,
            revision,
            actor,
            "Edit curtain wall",
            feature,
            definition,
            inputs,
            body,
            vec![],
        )
    } else {
        create(
            session,
            revision,
            actor,
            "Create curtain wall",
            ArchitectureRequest {
                feature: EntityId::new(),
                body,
                name: name.into(),
                inputs,
                definition,
                material: None,
            },
            vec![],
        )
    }
}
