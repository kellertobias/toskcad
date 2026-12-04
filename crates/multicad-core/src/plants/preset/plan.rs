//! Authored linework tied to the same exposed dimensions as the plant solid.
use super::{ConstraintKind, Curve, CurveKind, dimension};
use crate::{
    commands::Session,
    constraint_sketch::{Axis, Point, source::Source},
    document::{DocumentError, EntityId},
    parameters::Unit,
    plants::{PlantKind, invalid},
};

pub(super) fn draw(
    session: &Session,
    source: &mut Source,
    id: &impl Fn(u32) -> EntityId,
    kind: PlantKind,
    spread: EntityId,
) -> Result<(), DocumentError> {
    let center = id(32);
    source.sketch.points.push(Point {
        id: center,
        position_mm: [0., 0.],
    });
    source.add_constraint(ConstraintKind::Fix { point: center });
    source
        .sketch
        .constraints
        .last_mut()
        .expect("fixed origin")
        .id = id(33);
    let mut plan = Plan {
        session,
        spread_mm: session
            .parameters()
            .value(spread, Unit::Millimeter)
            .map_err(|error| invalid(error.to_string()))?,
        center,
        ids: (100..).map(id),
        source,
    };
    // The full-size circle preserves the exact outer spread at every orientation.
    plan.circle(center, "=$spread")?;
    match kind {
        PlantKind::Tree => {
            plan.circle(center, "=$trunk_diameter")?;
            // Forked limbs give the crown a recognizable plan symbol without a fill.
            for [junction, first, second] in [
                [[-0.16, 0.16], [-0.31, 0.19], [-0.16, 0.33]],
                [[0.15, 0.12], [0.20, 0.29], [0.33, 0.12]],
                [[0.05, -0.18], [-0.09, -0.33], [0.20, -0.25]],
            ] {
                let a = plan.point(junction)?;
                let b = plan.point(first)?;
                let c = plan.point(second)?;
                for [start, end] in [[center, a], [a, b], [a, c]] {
                    plan.curve(CurveKind::Line { start, end });
                }
            }
        }
        PlantKind::Shrub => {
            // A cluster of foliage lobes reads differently from a branching tree.
            for xy in [[0., 0.18], [-0.17, -0.09], [0.17, -0.09]] {
                let center = plan.point(xy)?;
                plan.circle(center, "=$spread * 0.4")?;
            }
        }
    }
    Ok(())
}

struct Plan<'a, I> {
    session: &'a Session,
    spread_mm: f64,
    center: EntityId,
    ids: I,
    source: &'a mut Source,
}

impl<I: Iterator<Item = EntityId>> Plan<'_, I> {
    fn next_id(&mut self) -> EntityId {
        self.ids.next().expect("plant plan identity range")
    }

    fn constrain(&mut self, kind: ConstraintKind) {
        let id = self.next_id();
        self.source.add_constraint(kind);
        self.source
            .sketch
            .constraints
            .last_mut()
            .expect("new constraint")
            .id = id;
    }

    fn point(&mut self, relative: [f64; 2]) -> Result<EntityId, DocumentError> {
        let point = self.next_id();
        self.source.sketch.points.push(Point {
            id: point,
            position_mm: relative.map(|ratio| ratio * self.spread_mm),
        });
        for (axis, ratio) in [Axis::X, Axis::Y].into_iter().zip(relative) {
            self.constrain(ConstraintKind::Distance {
                a: self.center,
                b: point,
                axis,
                dimension: dimension(self.session.document(), &format!("=$spread * {ratio}"))?,
            });
        }
        Ok(point)
    }

    fn curve(&mut self, kind: CurveKind) -> EntityId {
        let id = self.next_id();
        self.source.sketch.curves.push(Curve {
            id,
            construction: false,
            kind,
        });
        id
    }

    fn circle(&mut self, center: EntityId, diameter: &str) -> Result<(), DocumentError> {
        let dimension = dimension(self.session.document(), diameter)?;
        let diameter_mm = dimension
            .value_in(Unit::Millimeter, Some(self.session.parameters()))
            .map_err(invalid)?;
        let curve = self.curve(CurveKind::Circle {
            center,
            radius_mm: diameter_mm / 2.,
        });
        self.constrain(ConstraintKind::Diameter { curve, dimension });
        Ok(())
    }
}
