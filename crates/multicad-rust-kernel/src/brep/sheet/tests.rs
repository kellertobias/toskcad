//! Open-shell admission at the boundary level.
use super::*;
use crate::brep::{Shell, Solid};
use crate::step_read::brep::read_solids;

const FRUSTUM: &str =
    include_str!("../../../../multicad-app/tests/fixtures/exchange/corpus/occt-cone-frustum.step");

fn frustum() -> Solid {
    read_solids(FRUSTUM, 1e-7, None).unwrap().remove(0)
}

#[test]
fn an_open_shell_fails_closed_validation_and_passes_open_validation() {
    let closed = frustum().boundary().clone();
    assert_eq!(closed.validate(), Ok(()));
    assert_eq!(closed.validate_open(), Ok(()));
    // Without its top cap the frustum is open: its rim is used once.
    let mut open = closed.clone();
    let cap = (0..open.faces.len())
        .find(|&f| matches!(open.faces[f].surface, crate::brep::Surface::Plane(_)))
        .unwrap();
    open.shells[0].faces.retain(|&f| f != cap);
    assert_eq!(open.validate(), Err(Error::Invalid));
    // The cap's face record is still in the boundary but no shell owns it.
    assert_eq!(open.validate_open(), Err(Error::Invalid));
    open.faces.remove(cap);
    for face in &mut open.shells[0].faces {
        if *face > cap {
            *face -= 1;
        }
    }
    // Its rim edge is now used by one face only.
    {
        assert_eq!(open.validate_open(), Ok(()));
        let sheet = Sheet::new(open.clone(), 1e-7, None).unwrap();
        let solid_area: f64 = frustum().faces().iter().map(|f| f.area_mm2).sum();
        assert!(sheet.area_mm2() < solid_area);
        assert_eq!(sheet.border_edges().len(), 1);
        let moved = sheet.moved(&|p| [p[0], p[1], p[2] + 2.], &|v| v).unwrap();
        assert!((moved.bounds_mm()[0][2] - sheet.bounds_mm()[0][2] - 2.).abs() <= 1e-12);
        assert_eq!(moved.area_mm2(), sheet.area_mm2());
        assert_eq!(moved.face_bounds_mm().unwrap().len(), sheet.faces().len());
    }
}

#[test]
fn a_sheet_is_exactly_one_unreversed_shell() {
    let boundary = frustum().boundary().clone();
    let mut two = boundary.clone();
    two.shells.push(Shell {
        faces: vec![],
        reversed: false,
    });
    assert_eq!(Sheet::new(two, 1e-7, None).unwrap_err(), Error::Invalid);
    let mut reversed = boundary.clone();
    reversed.shells[0].reversed = true;
    assert_eq!(
        Sheet::new(reversed, 1e-7, None).unwrap_err(),
        Error::Invalid
    );
    let stop: &dyn Fn() -> bool = &|| true;
    assert_eq!(
        Sheet::new(boundary.clone(), 1e-7, Some(stop)).unwrap_err(),
        Error::Cancelled
    );
    assert_eq!(
        Sheet::new(boundary, f64::NAN, None).unwrap_err(),
        Error::Invalid
    );
}
