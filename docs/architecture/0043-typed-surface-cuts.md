# ADR-0043: Cut solids with surface bodies as a typed operation

| | |
| --- | --- |
| Status | Implemented in kernel, document, Model UI and MCP; macOS interaction and human acceptance pending |
| Date | 2026-11-30 |
| Decider | Claude within CAD-366 implementation scope |

## Context

CAD-363 added surface bodies: open sheets from STEP files, kept beside
Parts as `import.step_surface` reference bodies with no volume. CAD-366
asks for a surface to cut a solid into closed volumes, keeping both sides
or one, without thickening the surface, without cutting with its display
mesh and without silently extending it.

The Rust kernel has no general B-rep Boolean. It has exact providers for
planar material, for boxes, extrusions and cylinders against parallel
profile extrusions, and a plane split.

## Decision

Add `model.surface_split` schema 1, a feature of its own rather than a
Boolean or Split tool kind. Each kept side (front, back) is one feature and
one Part with identities allocated once per request. Front is where the
surface's face normal points, so identity never depends on fragment order,
volume or position. The target is consumed and the surface is not. The
feature links the target producer and the cutter, so editing either
rebuilds it. A cutter that is gone fails document validation until the cut
is pointed at another surface (`prepare_surface_split_cutter`). UI and MCP
apply the same prepared transaction after native evaluation.

`Solid::split_by_surface` builds the two pieces with the exact providers
against the half-space or solid cylinder of the surface's support. That
support is unbounded, so each piece is read back as an exact boundary and
every edge of its faces on the support must lie inside the surface's
represented extent. A cut that needs more surface is refused as
`not_spanning`.

| Family | Cutter |
| --- | --- |
| Plane | One planar face whose boundary is a convex polygon of straight edges, no holes |
| Circular cylinder | One cylindrical face trimmed to a whole band (two circles across the axis) or a patch (two rulings and two circular arcs across the axis) |

| Limit | Value |
| --- | --- |
| Cut edge outside the surface | at most 10 linear tolerances (1e-6 mm by default) |
| Volume conservation | front + back within 1e-8 of the target volume, or twice the linear tolerance times the half-surface of its bounds when larger |
| Pieces per side | one connected closed solid |

Targets are those the providers take: planar-faced solids for planes, and
boxes, extrusions and cylinders whose axis is parallel to a cylindrical
cutter. A retained planar prism along the cutter axis, such as a box read
from a mixed STEP file, is re-expressed as the exact extrusion of its cap
when the volumes agree.

Refusals are typed and leave the document unchanged: `unsupported_cutter`,
`nonintersecting`, `tangent`, `not_spanning`, `disconnected_side` and
`invalid`.

## Consequences

- Other surface families (cones, spheres, splines), concave or holed
  planar cutters, multi-face sheets and cylinders oblique to the target's
  axis are refused with a reason, not approximated.
- Surface bodies move rigidly with a placement of their own (CAD-454). A
  cut rebuilds from the placed sheet with the same Parts, or fails with
  the refusal code when the move breaks it; MCP refuses such a move before
  it commits. A reimported moved sheet without a name still becomes a new
  surface body.
