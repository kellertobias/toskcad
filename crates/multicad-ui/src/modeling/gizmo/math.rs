use super::{GizmoBasis, Handle};
use multicad_core::{
    constraint_sketch::Dimension,
    model::{self, NumericTransform},
    parameters::{EvaluatedParameters, LengthUnit, Unit, exact_length_mm, parse_length},
};
use multicad_precision::PortableMath as _;
pub(crate) type Point = [f64; 3];
pub(crate) fn dot(a: Point, b: Point) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| a * b).sum()
}
pub(crate) fn add(a: Point, b: Point) -> Point {
    std::array::from_fn(|i| a[i] + b[i])
}
pub(crate) fn sub(a: Point, b: Point) -> Point {
    std::array::from_fn(|i| a[i] - b[i])
}
pub(crate) fn mul(a: Point, b: f64) -> Point {
    a.map(|a| a * b)
}
pub(crate) fn cross(a: Point, b: Point) -> Point {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn parallel_axes(a: Point, b: Point) -> bool {
    let perpendicular = cross(a, b);
    dot(perpendicular, perpendicular) <= (16. * f64::EPSILON).powi(2)
}
fn number(d: &Dimension, unit: Unit, parameters: &EvaluatedParameters) -> Result<f64, String> {
    let value = match d {
        Dimension::Literal {
            value,
            unit: source,
        } => {
            let source = Unit::parse(source).ok_or("Unknown transform unit")?;
            if source.dimension() != unit.dimension() {
                return Err("Incompatible transform unit".into());
            }
            value * source.scale() / unit.scale()
        }
        Dimension::Expression { expression } => expression
            .evaluate(parameters)
            .map_err(|e| e.to_string())?
            .in_unit(unit)
            .ok_or("Incompatible transform formula")?,
    };
    if !value.is_finite() {
        return Err("Nonfinite transform control".into());
    }
    Ok(value)
}
#[derive(Clone, Copy, Debug)]
pub(crate) struct Values {
    pub translation: Point,
    pub pivot: Point,
    pub axis: Point,
    pub angle_deg: f64,
}
impl Values {
    pub fn read(
        source: &NumericTransform,
        parameters: &EvaluatedParameters,
    ) -> Result<Self, String> {
        source.validate().map_err(|e| e.to_string())?;
        let three = |values: &[Dimension; 3]| -> Result<Point, String> {
            Ok([
                number(&values[0], Unit::Millimeter, parameters)?,
                number(&values[1], Unit::Millimeter, parameters)?,
                number(&values[2], Unit::Millimeter, parameters)?,
            ])
        };
        Ok(Self {
            translation: three(&source.translation)?,
            pivot: three(&source.pivot)?,
            axis: source.axis,
            angle_deg: number(&source.angle, Unit::Degree, parameters)?,
        })
    }
    pub fn origin(self) -> Point {
        add(self.pivot, self.translation)
    }
}
pub(crate) fn translated(
    source: &NumericTransform,
    values: Values,
    delta: Point,
) -> Result<NumericTransform, String> {
    translated_with_tolerance(source, values, delta, 1e-10)
}
fn translated_with_tolerance(
    source: &NumericTransform,
    values: Values,
    delta: Point,
    tolerance: f64,
) -> Result<NumericTransform, String> {
    let mut result = source.clone();
    for (i, delta) in delta.into_iter().enumerate() {
        if delta.abs() > tolerance {
            result.translation[i] = model::length(values.translation[i] + delta);
        }
    }
    result.validate().map_err(|e| e.to_string())?;
    Ok(result)
}
pub(in crate::modeling) fn axis_angle(rotation: [[f64; 3]; 3]) -> Result<(Point, f64), String> {
    let trace = rotation[0][0] + rotation[1][1] + rotation[2][2];
    let choices = [
        1. + 2. * rotation[0][0] - trace,
        1. + 2. * rotation[1][1] - trace,
        1. + 2. * rotation[2][2] - trace,
        1. + trace,
    ];
    let k = (0..4)
        .max_by(|a, b| choices[*a].total_cmp(&choices[*b]))
        .unwrap();
    let mut q = [0.; 4];
    q[k] = choices[k].max(0.).sqrt() * 0.5;
    let denominator = 4. * q[k];
    if denominator < 1e-12 {
        return Err("Rotation has no stable axis representation".into());
    }
    match k {
        3 => {
            q[0] = (rotation[2][1] - rotation[1][2]) / denominator;
            q[1] = (rotation[0][2] - rotation[2][0]) / denominator;
            q[2] = (rotation[1][0] - rotation[0][1]) / denominator;
        }
        0 => {
            q[1] = (rotation[1][0] + rotation[0][1]) / denominator;
            q[2] = (rotation[2][0] + rotation[0][2]) / denominator;
            q[3] = (rotation[2][1] - rotation[1][2]) / denominator;
        }
        1 => {
            q[0] = (rotation[1][0] + rotation[0][1]) / denominator;
            q[2] = (rotation[2][1] + rotation[1][2]) / denominator;
            q[3] = (rotation[0][2] - rotation[2][0]) / denominator;
        }
        _ => {
            q[0] = (rotation[2][0] + rotation[0][2]) / denominator;
            q[1] = (rotation[2][1] + rotation[1][2]) / denominator;
            q[3] = (rotation[1][0] - rotation[0][1]) / denominator;
        }
    }
    let norm = dot([q[0], q[1], q[2]], [q[0], q[1], q[2]]) + q[3] * q[3];
    if !norm.is_finite() || norm < 1e-12 {
        return Err("Invalid rotation representation".into());
    }
    let sign = if q[3] < 0. { -1. } else { 1. };
    q = q.map(|x| x / norm.sqrt() * sign);
    let sine = dot([q[0], q[1], q[2]], [q[0], q[1], q[2]]).sqrt();
    if sine < 1e-12 {
        return Ok(([0., 0., 1.], 0.));
    }
    Ok((
        [q[0] / sine, q[1] / sine, q[2] / sine],
        (2. * sine.portable_atan2(q[3])).to_degrees(),
    ))
}
pub(crate) fn rotated(
    source: &NumericTransform,
    values: Values,
    axis: Point,
    angle_deg: f64,
    parameters: &EvaluatedParameters,
) -> Result<NumericTransform, String> {
    if angle_deg.abs() < 1e-10 {
        return Ok(source.clone());
    }
    let axis = mul(axis, 1. / dot(axis, axis).sqrt());
    let source_axis = mul(values.axis, 1. / dot(values.axis, values.axis).sqrt());
    let mut result = source.clone();
    if parallel_axes(axis, source_axis) {
        result.angle = model::angle(values.angle_deg + angle_deg * dot(axis, source_axis).signum());
    } else {
        let delta = NumericTransform {
            pivot: values.origin().map(model::length),
            axis,
            angle: model::angle(angle_deg),
            ..Default::default()
        }
        .resolve(parameters)
        .map_err(|e| e.to_string())?;
        let desired = source
            .resolve(parameters)
            .and_then(|p| p.then(delta))
            .map_err(|e| e.to_string())?;
        let (axis, angle) = axis_angle(desired.rotation)?;
        result.axis = axis;
        result.angle = model::angle(angle);
        let rotated = desired.vector(values.pivot);
        for (i, rotated) in rotated.into_iter().enumerate() {
            let translation = desired.translation_mm[i] - values.pivot[i] + rotated;
            if (translation - values.translation[i]).abs() > 1e-10 {
                result.translation[i] = model::length(translation);
            }
        }
    }
    result.validate().map_err(|e| e.to_string())?;
    Ok(result)
}

fn exact_axis(basis: GizmoBasis, handle: Handle) -> Result<Point, String> {
    basis.validate()?;
    let axis = match handle {
        Handle::Axis(i) | Handle::Rotate(i) => basis.axes[i],
        Handle::Plane(_) => return Err("Select a move axis or rotation ring".into()),
    };
    Ok(mul(axis, 1. / dot(axis, axis).sqrt()))
}

pub(in crate::modeling) fn angle_literal(text: &str) -> Result<f64, String> {
    let (number, unit) = if let Some(number) = text.strip_suffix("rad") {
        (number, Unit::Radian)
    } else {
        (
            text.strip_suffix("deg")
                .or_else(|| text.strip_suffix('°'))
                .unwrap_or(text),
            Unit::Degree,
        )
    };
    let value = number
        .trim()
        .replace(',', ".")
        .parse::<f64>()
        .map_err(|_| "Enter a number in degrees or radians")?;
    let degrees = match unit {
        Unit::Radian => value.to_degrees(),
        _ => value,
    };
    if !degrees.is_finite() {
        return Err("Enter a finite angle".into());
    }
    Ok(degrees)
}

/// Split the staged orientation into a fixed-axis twist followed on the
/// right by its swing. The twist quaternion is the normalized projection
/// of the original quaternion onto the real part and the ring axis.
fn twist_degrees(
    values: Values,
    axis: Point,
    rotation_reference: Option<(Point, f64)>,
) -> Result<f64, String> {
    let (source_axis, angle_deg) = rotation_reference.unwrap_or((values.axis, values.angle_deg));
    let norm = dot(source_axis, source_axis).sqrt();
    if !norm.is_finite() || norm < 1e-12 || !angle_deg.is_finite() {
        return Err("The current rotation has no valid axis and angle".into());
    }
    let source_axis = mul(source_axis, 1. / norm);
    let parallel = dot(source_axis, axis);
    if parallel_axes(source_axis, axis) {
        return Ok(angle_deg * parallel.signum());
    }
    let half = ((angle_deg % 360.) / 2.).to_radians();
    let (sin, cos) = half.portable_sin_cos();
    let projected = sin * parallel;
    if projected.abs().max(cos.abs()) <= 8. * f64::EPSILON {
        return Err(
            "This rotation has no absolute angle on the selected ring. Enter a signed change."
                .into(),
        );
    }
    let degrees = 2. * projected.portable_atan2(cos).to_degrees();
    Ok(if degrees > 180. {
        degrees - 360.
    } else if degrees < -180. {
        degrees + 360.
    } else {
        degrees
    })
}

pub(super) fn exact_display_value(
    source: &NumericTransform,
    parameters: &EvaluatedParameters,
    basis: GizmoBasis,
    handle: Handle,
    length_unit: LengthUnit,
    rotation_reference: Option<(Point, f64)>,
) -> Result<f64, String> {
    let values = Values::read(source, parameters)?;
    let axis = exact_axis(basis, handle)?;
    match handle {
        Handle::Axis(_) => Ok(length_unit.from_mm(dot(values.origin(), axis))),
        Handle::Rotate(_) => twist_degrees(values, axis, rotation_reference),
        Handle::Plane(_) => unreachable!("an exact axis was required"),
    }
}

pub(super) fn exact_transform(
    source: &NumericTransform,
    parameters: &EvaluatedParameters,
    basis: GizmoBasis,
    handle: Handle,
    text: &str,
    length_unit: LengthUnit,
    rotation_reference: Option<(Point, f64)>,
) -> Result<NumericTransform, String> {
    let values = Values::read(source, parameters)?;
    let axis = exact_axis(basis, handle)?;
    let text = text.trim().replace('−', "-").to_ascii_lowercase();
    let relative = text.starts_with(['+', '-']);
    let result = match handle {
        Handle::Axis(_) => {
            let input = parse_length(&text, length_unit)?;
            let length = exact_length_mm(
                &Dimension::Literal {
                    value: input.value,
                    unit: input.unit.symbol().into(),
                },
                parameters,
            )?
            .as_f64();
            let distance = if relative {
                length
            } else {
                length - dot(values.origin(), axis)
            };
            translated_with_tolerance(source, values, mul(axis, distance), 0.)?
        }
        Handle::Rotate(_) => {
            let angle = angle_literal(&text)?;
            let delta = if relative {
                angle
            } else {
                angle - twist_degrees(values, axis, rotation_reference)?
            };
            // Composing a world-axis delta on the left changes the twist
            // while retaining the swing and the displayed pivot.
            let mut next = rotated(source, values, axis, delta, parameters)?;
            next.translation = source.translation.clone();
            next
        }
        Handle::Plane(_) => unreachable!("an exact axis was required"),
    };
    result.resolve(parameters).map_err(|e| e.to_string())?;
    Ok(result)
}
/// Round a signed drag quantity to the nearest whole step. A missing,
/// nonpositive or nonfinite step leaves the value free.
pub(crate) fn snap_step(value: f64, step: Option<f64>) -> f64 {
    match step {
        Some(step) if step.is_finite() && step > 0. && value.is_finite() => {
            let snapped = (value / step).round() * step;
            // Avoid a signed zero so a snapped-back drag equals its source.
            if snapped == 0. { 0. } else { snapped }
        }
        _ => value,
    }
}
/// Snap an in-plane displacement independently along the two orthonormal
/// frame directions spanning that plane, so the grid follows the active
/// transform coordinates rather than world axes.
pub(crate) fn snap_planar(delta: Point, u: Point, v: Point, step: Option<f64>) -> Point {
    add(
        mul(u, snap_step(dot(delta, u), step)),
        mul(v, snap_step(dot(delta, v), step)),
    )
}
pub(crate) fn axis_parameter(ray: crate::viewport::Ray, origin: Point, axis: Point) -> Option<f64> {
    let direction = ray.direction();
    let w = sub(ray.origin(), origin);
    let parallel = dot(axis, direction);
    let denominator = 1. - parallel * parallel;
    if denominator.abs() < 1e-7 {
        return None;
    }
    let parameter = (dot(axis, w) - parallel * dot(direction, w)) / denominator;
    parameter.is_finite().then_some(parameter)
}
pub(crate) fn plane_point(
    ray: crate::viewport::Ray,
    origin: Point,
    normal: Point,
) -> Option<Point> {
    let denominator = dot(ray.direction(), normal);
    if denominator.abs() < 1e-8 {
        return None;
    }
    let t = dot(sub(origin, ray.origin()), normal) / denominator;
    (t.is_finite() && t >= 0.).then(|| add(ray.origin(), mul(ray.direction(), t)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use multicad_core::model::RigidPose;
    fn parameters() -> EvaluatedParameters {
        multicad_core::parameters::evaluate(
            &multicad_core::document::Document::new("Gizmo math").unwrap(),
        )
        .unwrap()
    }
    fn close(a: RigidPose, b: RigidPose) {
        for (a, b) in a
            .rotation
            .into_iter()
            .flatten()
            .chain(a.translation_mm)
            .zip(b.rotation.into_iter().flatten().chain(b.translation_mm))
        {
            assert!((a - b).abs() < 1e-9, "{a} != {b}");
        }
    }
    fn near(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-9, "{a} != {b}");
    }

    #[test]
    fn exact_gizmo_coordinates_use_the_displayed_anchor_and_current_draft() {
        let parameters = parameters();
        let basis = GizmoBasis::default();
        let unit = LengthUnit::Millimeter;
        let mut source = NumericTransform {
            pivot: [20., 8., 7.].map(model::length),
            translation: [10., 72., -10.].map(model::length),
            ..Default::default()
        };
        let value = |source: &NumericTransform, axis| {
            exact_display_value(source, &parameters, basis, Handle::Axis(axis), unit, None).unwrap()
        };
        near(value(&source, 0), 30.);
        for (command, x) in [("50", 50.), ("+10", 60.), ("-5", 55.)] {
            let next = exact_transform(
                &source,
                &parameters,
                basis,
                Handle::Axis(0),
                command,
                unit,
                None,
            )
            .unwrap();
            assert_eq!(next.translation[1..], source.translation[1..]);
            assert_eq!(next.pivot, source.pivot);
            near(value(&next, 0), x);
            source = next;
        }
        source = exact_transform(
            &source,
            &parameters,
            basis,
            Handle::Axis(1),
            "76",
            unit,
            None,
        )
        .unwrap();
        source = exact_transform(
            &source,
            &parameters,
            basis,
            Handle::Axis(2),
            "+4",
            unit,
            None,
        )
        .unwrap();
        for (axis, coordinate) in [55., 76., 1.].into_iter().enumerate() {
            near(value(&source, axis), coordinate);
        }
    }

    #[test]
    fn exact_gizmo_translation_preserves_the_other_rotated_components_and_reads_length_units() {
        let parameters = parameters();
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let basis = GizmoBasis {
            axes: [[s, s, 0.], [-s, s, 0.], [0., 0., 1.]],
        };
        let unit = LengthUnit::Inch;
        let mut source = NumericTransform {
            pivot: [30., 8., 7.].map(model::length),
            translation: [10., 72., -10.].map(model::length),
            ..Default::default()
        };
        let coordinates = |source: &NumericTransform| {
            std::array::from_fn::<_, 3, _>(|i| {
                exact_display_value(source, &parameters, basis, Handle::Axis(i), unit, None)
                    .unwrap()
            })
        };
        let initial = coordinates(&source);
        for (command, expected) in [("2", 2.), ("+2.54 cm", 3.), ("−0,5\"", 2.5)] {
            source = exact_transform(
                &source,
                &parameters,
                basis,
                Handle::Axis(0),
                command,
                unit,
                None,
            )
            .unwrap();
            let [x, y, z] = coordinates(&source);
            near(x, expected);
            near(y, initial[1]);
            near(z, initial[2]);
        }
    }

    #[test]
    fn exact_gizmo_rotation_sets_the_ring_twist_without_changing_the_swing_or_anchor() {
        let parameters = parameters();
        let unit = LengthUnit::Millimeter;
        let basis = GizmoBasis {
            axes: [[0., 1., 0.], [0., 0., 1.], [1., 0., 0.]],
        };
        let handle = Handle::Rotate(1);
        let orientation = |axis, angle| {
            NumericTransform {
                axis,
                angle: model::angle(angle),
                ..Default::default()
            }
            .resolve(&parameters)
            .unwrap()
        };
        let swing = orientation([1., 0., 0.], 40.);
        let spin = |twist| swing.then(orientation(basis.axes[1], twist)).unwrap();
        let (axis, angle) = axis_angle(spin(30.).rotation).unwrap();
        let mut source = NumericTransform {
            pivot: [3., 5., -7.].map(model::length),
            translation: [8., -4., 2.].map(model::length),
            axis,
            angle: model::angle(angle),
        };
        near(
            exact_display_value(&source, &parameters, basis, handle, unit, None).unwrap(),
            30.,
        );
        let values = Values::read(&source, &parameters).unwrap();
        for (command, twist) in [
            ("85", 85.),
            ("-30°", 55.),
            ("+0.5 RAD", 55. + 0.5_f64.to_degrees()),
        ] {
            let next =
                exact_transform(&source, &parameters, basis, handle, command, unit, None).unwrap();
            assert_eq!(next.translation, source.translation);
            assert_eq!(next.pivot, source.pivot);
            near(
                exact_display_value(&next, &parameters, basis, handle, unit, None).unwrap(),
                twist,
            );
            let mut expected = spin(twist);
            expected.translation_mm = sub(values.origin(), expected.vector(values.pivot));
            close(next.resolve(&parameters).unwrap(), expected);
            source = next;
        }
    }

    #[test]
    fn exact_gizmo_rotation_reads_the_actual_pose_for_incremental_adapters() {
        let parameters = parameters();
        let basis = GizmoBasis::default();
        let unit = LengthUnit::Millimeter;
        let handle = Handle::Rotate(2);
        let incremental = NumericTransform {
            pivot: [10., 20., 30.].map(model::length),
            ..Default::default()
        };
        let actual_pose = |angle| {
            NumericTransform {
                angle: model::angle(angle),
                ..incremental.clone()
            }
            .resolve(&parameters)
            .unwrap()
        };
        let mut pose = actual_pose(30.);
        for (command, expected) in [("50", 50.), ("60", 60.), ("+10", 70.), ("-5", 65.)] {
            let reference = Some(axis_angle(pose.rotation).unwrap());
            let delta = exact_transform(
                &incremental,
                &parameters,
                basis,
                handle,
                command,
                unit,
                reference,
            )
            .unwrap();
            pose = pose.then(delta.resolve(&parameters).unwrap()).unwrap();
            close(pose, actual_pose(expected));
            near(
                exact_display_value(
                    &incremental,
                    &parameters,
                    basis,
                    handle,
                    unit,
                    Some(axis_angle(pose.rotation).unwrap()),
                )
                .unwrap(),
                expected,
            );
        }
    }

    #[test]
    fn exact_gizmo_entry_rejects_invalid_values_and_allows_relative_rotation_at_singular_twist() {
        let parameters = parameters();
        let basis = GizmoBasis::default();
        let unit = LengthUnit::Millimeter;
        let source = NumericTransform {
            axis: [1., 0., 0.],
            angle: model::angle(180.),
            ..Default::default()
        };
        for (handle, command) in [
            (Handle::Axis(0), ""),
            (Handle::Axis(0), "12°"),
            (Handle::Axis(0), "1e309"),
            (Handle::Axis(0), "NaN"),
            (Handle::Axis(0), "++8"),
            (Handle::Rotate(0), "5 mm"),
            (Handle::Rotate(0), "inf rad"),
            (Handle::Plane(0), "50"),
            (Handle::Rotate(2), "50"),
        ] {
            assert!(
                exact_transform(&source, &parameters, basis, handle, command, unit, None).is_err()
            );
        }
        let turned = exact_transform(
            &source,
            &parameters,
            basis,
            Handle::Rotate(2),
            "+20",
            unit,
            None,
        )
        .unwrap();
        let delta = NumericTransform {
            angle: model::angle(20.),
            ..Default::default()
        }
        .resolve(&parameters)
        .unwrap();
        close(
            turned.resolve(&parameters).unwrap(),
            source.resolve(&parameters).unwrap().then(delta).unwrap(),
        );
    }

    #[test]
    fn mixed_axis_rotation_composes_about_the_displayed_translated_pivot_without_source_changes() {
        let p = parameters();
        let source = NumericTransform {
            translation: [model::length(8.), model::length(-4.), model::length(2.)],
            pivot: [model::length(3.), model::length(5.), model::length(-7.)],
            axis: [0., 0., 1.],
            angle: model::angle(37.),
        };
        for axis in [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.], [-1., 0., 0.]] {
            for angle in [-180., -90., 17., 90., 180., 270.] {
                let values = Values::read(&source, &p).unwrap();
                let output = rotated(&source, values, axis, angle, &p).unwrap();
                let delta = NumericTransform {
                    pivot: values.origin().map(model::length),
                    axis,
                    angle: model::angle(angle),
                    ..Default::default()
                }
                .resolve(&p)
                .unwrap();
                close(
                    output.resolve(&p).unwrap(),
                    source.resolve(&p).unwrap().then(delta).unwrap(),
                );
            }
        }
    }
    #[test]
    fn quaternion_representation_retains_exact_cardinal_and_half_turn_poses() {
        let p = parameters();
        for axis in [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.], [1., 2., 3.]] {
            for angle in [0., 90., 180., 270., 359.999] {
                let pose = NumericTransform {
                    axis,
                    angle: model::angle(angle),
                    ..Default::default()
                }
                .resolve(&p)
                .unwrap();
                let (a, d) = axis_angle(pose.rotation).unwrap();
                close(
                    pose,
                    NumericTransform {
                        axis: a,
                        angle: model::angle(d),
                        ..Default::default()
                    }
                    .resolve(&p)
                    .unwrap(),
                );
            }
        }
    }
    #[test]
    fn grid_and_angle_steps_round_to_the_nearest_increment_and_ignore_invalid_steps() {
        assert_eq!(snap_step(17., Some(10.)), 20.);
        assert_eq!(snap_step(14.9, Some(10.)), 10.);
        assert_eq!(snap_step(-16., Some(10.)), -20.);
        assert_eq!(snap_step(-4., Some(10.)), 0.);
        assert!(snap_step(-4., Some(10.)).is_sign_positive());
        assert_eq!(snap_step(3.7, Some(2.5)), 2.5);
        assert_eq!(snap_step(67., Some(45.)), 45.);
        assert_eq!(snap_step(68., Some(45.)), 90.);
        assert_eq!(snap_step(-200., Some(45.)), -180.);
        for step in [
            None,
            Some(0.),
            Some(-10.),
            Some(f64::NAN),
            Some(f64::INFINITY),
        ] {
            assert_eq!(snap_step(17.3, step), 17.3);
        }
        assert!(snap_step(f64::NAN, Some(10.)).is_nan());
    }
    #[test]
    fn planar_snapping_follows_a_rotated_frame_and_keeps_the_plane() {
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let (u, v) = ([s, s, 0.], [-s, s, 0.]);
        // 17 along u and 4 along v → 20 along u and 0 along v.
        let delta = add(mul(u, 17.), mul(v, 4.));
        let snapped = snap_planar(delta, u, v, Some(10.));
        let expected = mul(u, 20.);
        for i in 0..3 {
            assert!((snapped[i] - expected[i]).abs() < 1e-12);
        }
        let free = snap_planar(delta, u, v, None);
        for i in 0..3 {
            assert!((free[i] - delta[i]).abs() < 1e-12);
        }
    }
    #[test]
    fn pointer_axis_and_plane_solutions_are_finite_and_reject_edge_on_degeneracy() {
        let ray = crate::viewport::Ray::new([4., 5., 20.], [0., 0., -1.]).unwrap();
        assert_eq!(axis_parameter(ray, [0.; 3], [1., 0., 0.]), Some(4.));
        assert_eq!(plane_point(ray, [0.; 3], [0., 0., 1.]), Some([4., 5., 0.]));
        assert!(axis_parameter(ray, [0.; 3], [0., 0., 1.]).is_none());
        assert!(plane_point(ray, [0.; 3], [1., 0., 0.]).is_none());
    }
}
