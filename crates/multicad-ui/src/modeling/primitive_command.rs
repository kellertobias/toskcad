//! Translate command dimensions into the same source parameters as the native form.
use super::{ModelingTool, gizmo::math::angle_literal};
use multicad_core::{
    commands::Session,
    constraint_sketch::Dimension,
    model::{NumericTransform, PrimitiveFrame, PrimitiveParameters, angle},
    parameters::{self, BoundExpression, LengthUnit, Unit, parse_length},
    sketch::Datum,
};

pub(crate) fn command_length(
    session: &Session,
    text: &str,
    unit: Unit,
) -> Result<Dimension, String> {
    if let Some(source) = text.strip_prefix('=') {
        return Ok(Dimension::Expression {
            expression: BoundExpression::bind(session.document(), source, unit.symbol(), None)
                .map_err(|error| error.to_string())?,
        });
    }
    let input = parse_length(text, LengthUnit::Millimeter)?;
    let explicit = text.ends_with(|c: char| c.is_alphabetic() || matches!(c, '\'' | '"'));
    Ok(Dimension::Literal {
        value: input.value,
        unit: if explicit { input.unit } else { unit }.symbol().to_owned(),
    })
}

impl ModelingTool {
    pub(crate) fn primitive_arguments(
        self,
        session: &Session,
        args: &[&str],
    ) -> Result<PrimitiveParameters, String> {
        let count = match self {
            Self::Box => 6,
            Self::Cylinder => 5,
            Self::Sphere => 4,
            _ => return Err(self.usage().into()),
        };
        let Some((values, options)) = args.split_at_checked(count) else {
            return Err(self.usage().into());
        };
        let (mut plane, mut rotation, mut unit) = (None, None, None);
        for &token in options {
            if let Some(length) =
                Unit::parse(token).filter(|u| u.dimension() == parameters::Dimension::LENGTH)
            {
                if unit.replace(length).is_some() {
                    return Err(self.usage().into());
                }
            } else if self == Self::Sphere {
                return Err(self.usage().into());
            } else if let Some(datum) = Datum::parse(token) {
                if plane.replace(datum).is_some() {
                    return Err(self.usage().into());
                }
            } else if rotation
                .replace(angle_literal(token).map_err(|_| self.usage())?)
                .is_some()
            {
                return Err(self.usage().into());
            }
        }
        let base = plane.unwrap_or(Datum::Xy).frame();
        let pose = NumericTransform {
            axis: base.n,
            angle: angle(rotation.unwrap_or_default()),
            ..Default::default()
        }
        .resolve(session.parameters())
        .map_err(|e| e.to_string())?;
        let read = |i: usize| command_length(session, values[i], unit.unwrap_or(Unit::Millimeter));
        let frame = PrimitiveFrame {
            origin: [read(0)?, read(1)?, read(2)?],
            u: pose.vector(base.u),
            v: pose.vector(base.v),
        };
        let shape = match self {
            Self::Box => PrimitiveParameters::Box {
                size: [read(3)?, read(4)?, read(5)?],
                frame,
            },
            Self::Cylinder => PrimitiveParameters::Cylinder {
                radius: read(3)?,
                height: read(4)?,
                frame,
            },
            Self::Sphere => PrimitiveParameters::Sphere {
                radius: read(3)?,
                frame,
            },
            _ => unreachable!(),
        };
        shape
            .resolve(session.parameters())
            .map_err(|e| e.to_string())?;
        Ok(shape)
    }
}
