//! The retained boundary of one open sheet: a connected, consistently
//! oriented shell whose free border is bounded by edges used once.
//!
//! A sheet has no inside. It keeps faces, areas, bounds and its
//! tessellation, and deliberately offers no volume, mass, flux or
//! containment: those are meaningless without an enclosed region.
use super::domain::{self, Domain};
use super::solid::{Closure, Preparation, each_face, face_workers, prepare_boundary};
use super::{Boundary, Error, Interrupt, Point, Result, ensure, extent, mass};

/// The integrated properties of one face of a sheet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SheetFace {
    pub area_mm2: f64,
    pub centroid_mm: Point,
}

/// A validated open sheet: exactly one shell, connected, every edge used at
/// most once in each direction.
#[derive(Clone, Debug)]
pub struct Sheet {
    boundary: Boundary,
    tolerance: f64,
    domains: Vec<Domain>,
    faces: Vec<SheetFace>,
    area_mm2: f64,
    area_error_mm2: f64,
    bounds_mm: [Point; 2],
}

impl Sheet {
    /// Validate the open shell and integrate its face areas. `tolerance` is
    /// the largest admitted gap between a vertex, its edges and their faces.
    pub fn new(boundary: Boundary, tolerance: f64, interrupt: Interrupt<'_>) -> Result<Self> {
        let workers = face_workers(&boundary);
        Self::build(boundary, tolerance, interrupt, workers)
    }

    pub(super) fn build(
        boundary: Boundary,
        tolerance: f64,
        interrupt: Interrupt<'_>,
        workers: usize,
    ) -> Result<Self> {
        ensure(boundary.shells.len() == 1, Error::Invalid)?;
        ensure(!boundary.shells[0].reversed, Error::Invalid)?;
        let (boundary, samples) = prepare_boundary(
            boundary,
            tolerance,
            interrupt,
            Preparation::Full,
            Closure::Open,
        )?;
        let anchor = *boundary.vertices.first().ok_or(Error::Invalid)?;
        let integrate = |index: usize| {
            let face = &boundary.faces[index];
            domain::build(&boundary, index, &samples, tolerance).and_then(|domain| {
                let coarse = mass::integrate(&boundary, face, &domain, anchor, 1, tolerance)?;
                let fine = mass::integrate(&boundary, face, &domain, anchor, 2, tolerance)?;
                ensure(fine[1].is_finite() && fine[1] > 0., Error::Invalid)?;
                Ok((domain, coarse, fine))
            })
        };
        let mut integrated = each_face(boundary.faces.len(), workers, interrupt, &integrate);
        let mut domains = Vec::with_capacity(boundary.faces.len());
        let mut faces = Vec::with_capacity(boundary.faces.len());
        let mut area_error_mm2 = 0.;
        for index in 0..boundary.faces.len() {
            let Some(integrated) = integrated[index].take() else {
                return Err(Error::Cancelled);
            };
            let (domain, coarse, fine) = match integrated {
                Err(Error::Invalid)
                    if domain::degenerate(&boundary, index, &samples, tolerance)? =>
                {
                    return Err(Error::Unsupported);
                }
                other => other?,
            };
            area_error_mm2 += (fine[1] - coarse[1]).abs();
            faces.push(SheetFace {
                area_mm2: fine[1],
                centroid_mm: [fine[2] / fine[1], fine[3] / fine[1], fine[4] / fine[1]],
            });
            domains.push(domain);
        }
        let area_mm2: f64 = faces.iter().map(|face| face.area_mm2).sum();
        ensure(area_mm2.is_finite() && area_mm2 > 0., Error::Invalid)?;
        let bounds_mm = extent::bounds(&boundary, &domains)?;
        Ok(Self {
            boundary,
            tolerance,
            domains,
            faces,
            area_mm2,
            area_error_mm2,
            bounds_mm,
        })
    }

    pub fn boundary(&self) -> &Boundary {
        &self.boundary
    }

    pub fn tolerance(&self) -> f64 {
        self.tolerance
    }

    /// Total area of the trimmed faces.
    pub fn area_mm2(&self) -> f64 {
        self.area_mm2
    }

    /// The measured quadrature convergence of the area: the difference
    /// between the refined and the coarse rule, summed over the faces.
    pub fn area_error_mm2(&self) -> f64 {
        self.area_error_mm2
    }

    pub fn bounds_mm(&self) -> [Point; 2] {
        self.bounds_mm
    }

    /// Axis-aligned bounds of each trimmed face, in face order.
    pub fn face_bounds_mm(&self) -> Result<Vec<[Point; 2]>> {
        extent::face_bounds(&self.boundary, &self.domains)
    }

    pub fn faces(&self) -> &[SheetFace] {
        &self.faces
    }

    /// Edges used by exactly one face: the sheet's free border.
    pub fn border_edges(&self) -> Vec<usize> {
        let mut uses = vec![0usize; self.boundary.edges.len()];
        for face in &self.boundary.faces {
            for trim in &face.loops {
                for &(edge, _) in &trim.uses {
                    uses[edge] += 1;
                }
            }
        }
        (0..uses.len()).filter(|&edge| uses[edge] == 1).collect()
    }

    /// The same sheet under a rigid motion. `map` moves points and `linear`
    /// turns directions. Areas are invariant and are kept.
    pub fn moved(
        &self,
        map: &dyn Fn(Point) -> Point,
        linear: &dyn Fn(Point) -> Point,
    ) -> Result<Self> {
        let boundary = self.boundary.mapped(map, linear);
        let bounds_mm = extent::bounds(&boundary, &self.domains)?;
        Ok(Self {
            faces: self
                .faces
                .iter()
                .map(|face| SheetFace {
                    centroid_mm: map(face.centroid_mm),
                    ..*face
                })
                .collect(),
            boundary,
            bounds_mm,
            domains: self.domains.clone(),
            ..*self
        })
    }
}

#[cfg(test)]
mod tests;
