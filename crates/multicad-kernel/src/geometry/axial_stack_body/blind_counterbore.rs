//! A real rectangular-stock receiver, with no bounding-box substitution.
use super::*;
use axial_profile_stack::RectangularBlindCounterbore;

fn cardinal(axis: Point) -> bool {
    axis.iter().filter(|x| x.abs() == 1.).count() == 1
        && axis.iter().all(|x| *x == 0. || x.abs() == 1.)
}
fn exact_add(a: f64, b: f64) -> Option<f64> {
    let sum = a + b;
    let bb = sum - a;
    ((a - (sum - bb)) + (b - bb) == 0.).then_some(sum)
}

fn binary_coordinate(value: Rational) -> Option<f64> {
    let (numerator, denominator) = value.ratio();
    ((denominator as u64).is_power_of_two() && numerator.unsigned_abs() <= (1u64 << 53))
        .then(|| value.as_f64())
}

fn rectangular_stock(solid: &Solid) -> Option<(EntityId, PlaneFrame, [Point; 2])> {
    if let Some((prism, placement)) = solid.rust_prism_frame() {
        if prism.rounded_end().is_some() || prism.inner_loops().len() != 0 {
            return None;
        }
        let [x, y, z] = prism.dimensions().map(binary_coordinate);
        return Some((
            EntityId::from_uuid_bits(prism.feature()),
            placement,
            [[0.; 3], [x?, y?, z?]],
        ));
    }
    let placed = solid.polygon_prism()?;
    let [ring] = placed.prism.rings() else {
        return None;
    };
    let [a, b, c, d] = ring.as_slice() else {
        return None;
    };
    if !placed.prism.circular_holes().is_empty()
        || !placed.pockets.is_empty()
        || placed.bore_treatments.is_some()
        || a[0] == c[0]
        || a[1] == c[1]
        || ![(a, b), (b, c), (c, d), (d, a)]
            .into_iter()
            .all(|(p, q)| (p[0] == q[0]) != (p[1] == q[1]))
    {
        return None;
    }
    let [ax, ay] = a.map(binary_coordinate);
    let [cx, cy] = c.map(binary_coordinate);
    let (ax, ay, cx, cy) = (ax?, ay?, cx?, cy?);
    let height = binary_coordinate(placed.prism.height())?;
    let (bottom, top) = if placed.reverse_sweep {
        (-height, 0.)
    } else {
        (0., height)
    };
    Some((
        placed.feature,
        placed.frame,
        [
            [ax.min(cx), ay.min(cy), bottom],
            [ax.max(cx), ay.max(cy), top],
        ],
    ))
}

impl Solid {
    /// Cut one two-radius blind recess in an unmachined rectangular prism.
    /// Only exact cardinal source charts and exactly transferable dimensions
    /// are admitted here; other stock is never replaced by its bounds.
    pub fn rust_cut_rectangular_blind_counterbore(
        &self,
        spec: CylindricalBlindPocketSpec,
        entry: PlaneFrame,
        feature: EntityId,
        policy: GeometryPolicy,
        interrupt: Option<&dyn Fn() -> bool>,
    ) -> Result<Self, GeometryError> {
        let check = || {
            if interrupt.is_some_and(|f| f()) {
                Err(error(
                    "blind counterbore",
                    GeometryErrorKind::Cancelled,
                    "Receiving cut superseded",
                ))
            } else {
                Ok(())
            }
        };
        let unsupported = || {
            error(
                "blind counterbore",
                GeometryErrorKind::Unsupported,
                "A rectangular blind counterbore requires one unmachined box with an exact cardinal entry chart",
            )
        };
        check()?;
        policy.validate()?;
        entry.checked(policy)?;
        if self.policy != policy || policy.boolean_fuzzy_mm != 0. || feature.is_nil() {
            return Err(input(
                "Receiving cut requires a distinct identity and the stock's exact policy",
            ));
        }
        let (stock, placement, [lo, hi]) = rectangular_stock(self).ok_or_else(unsupported)?;
        if stock == feature {
            return Err(input("Receiving and stock identities must differ"));
        }
        let axes = [entry.u, entry.v, entry.normal()];
        let source_axes = [placement.u, placement.v, placement.normal()];
        if !axes.into_iter().chain(source_axes).all(cardinal) {
            return Err(unsupported());
        }
        // Recheck every coordinate transfer, rather than accepting rounded
        // offsets from the general profile-union recognition helper.
        let delta: Point = std::array::from_fn(|i| placement.origin[i] - entry.origin[i]);
        for (i, value) in delta.iter().enumerate() {
            if exact_add(placement.origin[i], -entry.origin[i]) != Some(*value) {
                return Err(unsupported());
            }
        }
        let mut spans = [[0.; 2]; 3];
        for (i, axis) in source_axes.into_iter().enumerate() {
            let mapped = axes.map(|a| dot(axis, a));
            let coordinate = mapped
                .iter()
                .position(|v| v.abs() == 1.)
                .ok_or_else(unsupported)?;
            let start = dot(delta, axes[coordinate]);
            let a = exact_add(start, mapped[coordinate] * lo[i]).ok_or_else(unsupported)?;
            let b = exact_add(start, mapped[coordinate] * hi[i]).ok_or_else(unsupported)?;
            spans[coordinate] = [a.min(b), a.max(b)];
        }
        let [[x_min, x_max], [y_min, y_max], [z_min, height]] = spans;
        if z_min != 0. {
            return Err(unsupported());
        }
        let seat = spec
            .seat
            .ok_or_else(|| input("A counterbore requires its actual seat dimensions"))?;
        let geometry = ProfileStack::blind_counterbore(
            RectangularBlindCounterbore {
                min_mm: [x_min, y_min],
                max_mm: [x_max, y_max],
                height_mm: height,
                bore_radius_mm: spec.radius_mm,
                bore_depth_mm: spec.depth_mm,
                seat_radius_mm: seat.radius_mm,
                seat_depth_mm: seat.depth_mm,
                minimum_wall_mm: spec.minimum_wall_mm,
                minimum_floor_mm: spec.minimum_floor_mm,
            },
            policy.linear_tolerance_mm,
            policy.minimum_feature_mm,
        )
        .map_err(|cause| {
            error(
                "blind counterbore",
                if cause == axial_profile_stack::Error::Invalid {
                    GeometryErrorKind::Input
                } else {
                    GeometryErrorKind::Unsupported
                },
                "Counterbore dimensions must preserve the actual stock wall, shoulder and floor",
            )
        })?;
        let original = self.rust_topology().ok_or_else(unsupported)??;
        let mut inherited_frames = Vec::with_capacity(geometry.faces().len());
        let origins = geometry
            .faces()
            .iter()
            .enumerate()
            .map(|(i, face)| {
                let mut ancestry = BTreeSet::new();
                let mut anchors = Vec::new();
                if let Support::Plane { normal } = face.support
                    && face.sources[0] <= 5
                {
                    let center = position(entry, face.center_mm);
                    let normal = vector(entry, normal);
                    for original in &original.elements {
                        if let Some(AnalyticGeometry::Plane { frame }) = original.geometry
                            && dot(normal, frame.normal()) == 1.
                            && dot(
                                std::array::from_fn(|j| center[j] - frame.origin_mm[j]),
                                normal,
                            ) == 0.
                        {
                            ancestry.extend(original.origins.iter().cloned());
                            anchors.extend(original.frames.iter().map(|a| AnchoredFrame {
                                origin: a.origin.clone(),
                                frame: ReferenceFrame {
                                    origin_mm: local(entry, a.frame.origin_mm),
                                    u: axes.map(|axis| dot(axis, a.frame.u)),
                                    v: axes.map(|axis| dot(axis, a.frame.v)),
                                },
                            }));
                        }
                    }
                }
                inherited_frames.push(anchors);
                std::iter::once(Origin {
                    source: feature,
                    role: format!("receiving.face.{i}"),
                })
                .chain(ancestry)
                .collect()
            })
            .collect();
        check()?;
        AxialStackBody::place_with_frames(
            geometry,
            entry,
            feature,
            origins,
            inherited_frames,
            policy,
        )
    }
}

#[cfg(test)]
mod tests;
