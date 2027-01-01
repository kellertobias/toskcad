# Sheet metal

Sheet-metal parts are ordinary model features in the canonical document.
The window and the MCP server use the same core API.

| Code | Contents |
| --- | --- |
| `crates/multicad-core/src/model/sheet_metal/` | Source types, resolution of stock and bend inputs, and transactions |
| `crates/multicad-model/src/sheet_metal.rs` | Native sheet solids, flat patterns, sheet records and solid conversion |
| `crates/multicad-core/src/model/sheet_metal/edges.rs` | Base edges, flange guides and the flange pre-check |
| `crates/multicad-ui/src/modeling/sheet.rs` | The window's Sheet part / flanges form |
| `crates/multicad-ui/src/modeling/sheet/edges.rs` | Edge picking, flange guides and the numbered edge diagram |
| `crates/multicad-mcp/src/tools/sheet_metal.rs` | MCP tools |

## Export individual STEP files for JLCPCB

1. Select the sheets in Model, or start with no selection to see all active sheets.
2. Choose **Export → Common → Sheet metal STEP** or enter `export-sheet-step`.
   Check one part for a single quote or several for a batch. Each checked
   design gets its own file. Repeated placements share one design.
3. Choose a destination and **Save set**. Check each filename, stock,
   thickness, bend count and warning in the preview. Use **Run export set**
   to write the files. A saved set keeps its selected part IDs when you
   reopen the project. Edit the selection to add new parts.
4. Upload the individual `.step` files from the output folder. Select the
   matching material, gauge, finish and quantity for each design. Use the same
   base filename for any corresponding drawings. JLC limits an upload to
   20 drawings and 100 MB per file. ToskCAD limits each STEP to 64 MiB.

The export uses each part's current folded solid in millimeters, including
cutouts, bends and receiving holes. Hardware and assembly placements stay
out of the file. The exporter blocks the set if a chosen part lacks a single
current sheet solid, its base thickness disagrees with the stock, or the
gauge is outside the [listed thicknesses](https://jlccnc.com/help/article/sheet-metal-fabrication-file-requirements).
Use ordinary STEP for custom stock or parts with generic edits that no
longer carry a sheet layout.

The [fabrication guide](https://jlccnc.com/help/article/sheet-metal-fabrication-guidelines)
informs the bend-radius, cutting-diameter and hole-spacing warnings. Hole
checks cover circular cutouts and mounting holes on the same face. Review
sketch profiles, bend clearances, material availability and tooling with the
supplier. ToskCAD preserves your dimensions and does not submit an order.
For assembly fit or installed hardware, JLC requires a combined model.
Provide matching engineering drawings for tolerances, threads, rivets and
weld paths. Marking artwork has its own drawing requirements.

### Configure and run the export through MCP

1. Call `sheet_metal` with `{}`. Copy the current `revision` and the
   `part` IDs of the sheets you want. Use the part ID even for a bent sheet.
2. Call `set_sheet_step_export` with values like these, substituting your
   revision and IDs.

   ```json
   {"expected_revision":4,"name":"Enclosure","parts":["<lid-part-id>","<base-part-id>"],"filename_template":"shop-{part}"}
   ```

   Use one part ID for a single design. The result gives the set ID and
   revision. If the desktop queues the change for review, wait for approval.
   Call `sheet_step_exports` to see the saved selections and current revision.
   To revise a set, pass its `set` ID and the full new `parts` list.
   Omitting the name or template keeps its previous value.
3. Call `export_sheet_step` with
   `{"expected_revision":5,"set":"<set-id>","preview_only":true}`.
   Check `can_run`, recipe findings and each file's `sheet_step.warnings`.
   Preview requires no output directory.
4. Repeat with `"preview_only":false` to write the files. Each run creates
   a new folder under the desktop's **MCP Exports** or the headless server's
   `--export-dir`. Use the returned `files[].path` for each upload. Save the
   project to keep the configuration.

## Sheet stock

Sheet parts use stock library entries with a sheet specification. The
stock is defined in Project → Materials or with `create_sheet_stock`, and
holds:

- the thickness;
- the sheet length and width;
- a default inside bend radius;
- a default K-factor (neutral-axis position as a fraction of thickness);
- its manufacturing Material.

The sheet solid takes its thickness from the stock, so a stock thickness
edit rebuilds every sheet part that uses it.

## Sheet parts

A **sheet part** is a `sheet_metal.part` feature (schema 1, capability
`sheet_metal.part.1`) with one output Part. A new sheet Part gets the
stock's Material and a manufacturing-properties record of its stock. A
stock change on an existing part moves its Material and stock assignment
with it.

The part has one of three bases:

- **Rectangle.** A length (u) and width (v) on the XY, XZ or YZ plane, with
  its minimum corner at a world origin. Every size can be a parameter
  expression.
- **Sketch region.** A solved sketch region, openings included. The base
  face lies on the sketch plane.
- **Contour.** Exact line and arc loops captured from a converted solid,
  with the frame of its stationary face. The source Part is recorded for
  traceability but does not drive the sheet.

The base face is the **stationary face**. The material runs the stock
thickness along u × v from it, or the other way when the part is
reversed. The four edge faces of a rectangle base carry the provenance
roles `sheet.base.edge.0` to `sheet.base.edge.3`.

### Bend inputs

The inside bend radius and the K-factor are separate editable values:

- without an override, each comes from the stock;
- a part may override either one; the radius is a length and the K-factor
  a ratio, and both may be parameter expressions;
- resolution reports where each value came from (`stock` or `part`).

The values are refused when the radius is negative or the K-factor lies
outside 0–1. They are inputs to bending, not universal constants and not
machine or tooling data.

## Flanges, hems, jogs and S bends

A sheet part holds a list of flanges. Each flange sits on one straight edge
of the base outer loop, at most one per edge. Rectangle edges are numbered
0 (v = 0), 1 (u = length), 2 (v = width) and 3 (u = 0). A flange keeps its
forming intent as one of four kinds:

- **Bend.** One bend of an angle above 0° and at most 180°, then a straight
  leg.
- **Hem.** A 180° fold whose leg lies a gap from the base face. The inside
  radius is half the gap, so a hem needs a positive gap.
- **Jog.** Two opposite bends of an angle up to 90° that offset the leg.
  The offset is measured between the base face and the leg's matching face.
  An offset too small for the two bends is refused with the minimum.
- **S bend.** Set the angle and straight length between the two tangent
  points. For a nesting lip, try 45°, a 1 mm straight and a 15 mm final leg.
  The second bend turns back 45° so the leg runs parallel to the base.
  The actual offset depends on the angle, thickness and bend radius. Choose
  **Jog** instead if the mating clearance requires a particular offset.
  Check short straights with the shop before ordering.

Every flange also records:

- the direction: **up** toward the material side, or **down** away from it;
- the straight leg length beyond the last bend;
- an optional inside radius, otherwise the part's;
- optional start and end insets: gaps between the edge ends and the flange,
  for corners and seams;
- an optional rectangular relief at each inset end, cut into the base:
  width along the edge beyond the flange end (at most the inset) and depth
  into the base.

Every value can be a parameter expression.

### Folded geometry

The base keeps its outline; each bend starts at its base edge. A flange is
its cross-section swept along the edge:

- the cross-section is a strip of the sheet thickness made of bends and
  straight segments;
- a bend turns about an axis parallel to the edge, with the inside radius on
  the inside of the bend;
- the native solid is fused with the base.

A bend of angle θ, inside radius r, thickness t and width w therefore holds
θ/2 · ((r + t)² − r²) · w of material.

Bend faces carry the provenance roles `sheet.flange.<i>.bend.<j>.a` and
`.b`. Leg faces carry `sheet.flange.<i>.leg.a` and `.b`, and the end face
carries `sheet.flange.<i>.end`. These roles keep bends distinct from
ordinary edge fillets.

### Cutouts

A cutout is a circle or rectangle cut through one face:

- **Base cutouts** use base-frame (u, v) coordinates.
- **Flange cutouts** use the leg's coordinates: along the edge from the
  flange start, and along the leg from the end of its last bend.

A flange cutout moves with its leg when the angle, radius or thickness
changes. A cutout must lie wholly inside its face. The evaluator checks
that it removes exactly its area times the thickness.

### Choosing edges and checking flanges

`sheet_outline` numbers the base outline from the resolved sheet: each
edge's world ends, length, outward direction and whether it is straight.
Rectangle and captured-contour bases have an outline; a sketch-region base
needs its solved sketch and has none. Edges are numbered from 1 in the
window and in labels, and by their 0-based `edge` index in the source.

`flange_guides` gives each flange its mid-thickness cross-section, built
from the stock thickness and the flange's resolved inside radius:

- a bend turns the mid-surface on a radius r + t/2 about an axis on the
  inside of the bend, starting at the base edge;
- the guide carries the flange span after its insets, the leg start and
  end, and every bend's signed angle.

A guide annotates the folded part; it is not manufacturing geometry. The
test compares the guides swept over their spans with the bounds of the
native folded solid.

`check_flanges` (and `review_flanges`, which also returns the outline and
guides) reports before native evaluation:

- every invalid bend, each flange resolved on its own;
- insets that leave no flange, and reliefs wider than their inset;
- two flanges on neighboring edges with no inset at their shared corner,
  which touch there.

An empty result does not prove the part is valid: collisions with the base
or with distant flanges are found by native evaluation.

### What the evaluator refuses

The evaluator refuses these cases instead of building invalid material. The
error names the failing feature, and the document keeps its last valid part.

- **Corners and seams.** Two flanges that overlap or touch, for example at a
  shared corner. Give their insets a gap.
- **Base collisions.** A flange that runs into the base.
- **Edges.** A curved or missing edge, or insets that leave no flange.
- **Reliefs.** A relief wider than its inset.
- **Cutouts.** A cutout outside its face, or one that overlaps another
  cutout.
- **Fragments.** A part that falls apart into pieces.

## Attached hardware

A sheet part holds a list of **mounting patterns**, at most 32. Each
pattern has:

- a hardware preset;
- the face it attaches to: the base or a flange leg, in cutout coordinates;
- a side: the material side (along the face's thickness direction) or the
  base side;
- 1–64 points.

### Presets

| Preset | Items | Receiving hole | Dimension source |
| --- | --- | --- | --- |
| Screw | ISO 4762 socket head cap screw; optional ISO 7089 washers under the head and the nut; optional ISO 4032 nut | ISO 273 medium clearance | Nominal values of those standards for M3–M6 |
| Standoff | Hex standoff of a user length and width across flats | ISO 273 medium clearance | User-specified, not a standard |
| Insert | One catalogue insert or captive fastener | The catalogue hole diameter | The designation, source, body size and supported sheet thickness the user enters |
| Threaded stud, spacer stud or threaded nut | M3–M6, spot welded, press fit or riveted | Spot-welded studs sit on intact sheet. Weld nuts need clearance. Mechanical mounts use the specified installation hole. | Use the supplier's dimensions for the seat, body, exposed thread and rivet upset |

Nothing in a preset states torque, strength, installation force or
certification.

### Holes and Parts

The sheet cuts any required receiving holes like cutouts, with the id
`fastener.<pattern>.<point>`. They appear in the folded solid, the flat
pattern, the bend-proximity diagnostics and the DXF drill points.

Each purchased item of a pattern is its own Part, produced by a
`sheet_metal.hardware` feature (capability `sheet_metal.hardware.1`). The
feature references the sheet feature, the pattern index and the item. A
pattern of screws with washers and nuts therefore gives three Parts. Each
Part holds the item at every point, built natively on the evaluated sheet
face:

- the screw head sits over its washer;
- the shank runs through the hole;
- the nut and its washer sit on the opposite face.

Hardware Parts follow the sheet, so moving a pattern's points or the
flange it sits on moves the holes and the hardware together.

`prepare_sheet_fasteners` replaces the patterns in one transaction:

- Parts whose pattern and item remain keep their identities;
- items no longer needed are removed;
- new items get new Parts.

### Hardware records

`Model::sheet_hardware` lists every hardware Part as a separate BOM
identity. Each record contains:

- the designation and its dimension source;
- the quantity, measured as the number of solids in the Part;
- the receiving hole size;
- findings:
  - a screw shorter than its stack of sheet, washers and nut;
  - a sheet outside an insert's supported thickness range;
  - hardware that intersects the sheet.

## One folded and flat identity

The folded solid and the developed flat pattern are two evaluations of the
same feature. Both carry the same Part and feature identities.

`Model::sheet_metal` lists every evaluated sheet Part. Each record
contains:

- the Part, feature, Material and stock;
- the thickness, inside radius and K-factor, with their sources;
- the base kind and, for a converted part, its source Part;
- the measured thickness: from the base face to the nearest opposite face in
  the Part's final solid, so hem legs and jogs do not count;
- the volume and solid count;
- the flat pattern: exact loops in base-frame millimeters, outer loop
  counterclockwise and openings clockwise, with its size and area;
- every bend: flange, edge, direction, angle, inside radius, bend allowance,
  its zone along the developed flange and its center line in the flat
  pattern;
- review issues: a measured thickness that differs from the stock, or a
  Part stock assignment that differs from the sheet stock.

The flat pattern is extracted from the base face of a native developed
blank. It is never a projection of the folded solid. The blank is one
profile:

- the base outline, with each flange's developed rectangle spliced into
  its edge;
- relief notches in the outline;
- openings for base holes and every cutout.

A flange develops to its straight lengths plus a bend allowance of
θ · (r + K · t) per bend. Leg cutouts move out by the allowance. With a
K-factor of 0.5 the developed area times the thickness equals the folded
volume exactly, which the tests use as a cross-check.

Development fails with a reason when developed flanges overlap each other
or the base, when the blank falls apart, or when the extracted area differs
from the developed area. `Model::sheet_flat_pattern` returns the contours
for one feature.

## Unfolding a selected Part

`Model::unfold(document, part)` develops one sheet Part. It reads the model
and changes nothing: the Part keeps its folded geometry. It refuses:

- a Part that is not a sheet part;
- a sheet Part whose final solid comes from a later feature, because that
  feature would not be developed.

The result, `DevelopedPattern`, is the producer contract for flat outputs
such as DXF (CAD-105). It carries:

- the Part, feature, name and `units` (always `mm`);
- the base frame that places the pattern in the world;
- the thickness and the K-factor with its source;
- **cut loops**: closed exact loops, outer counterclockwise and openings
  (cutouts, base holes) clockwise. Relief notches are part of the outer
  loop.
- **bend lines**: each with a stable id `flange.<i>.bend.<j>`, a proposed
  order, its up or down direction, angle, inside radius, allowance,
  developed zone and center line;
- **drill points**: each circular cutout's id `cutout.<i>`, center and
  diameter;
- the size and area;
- diagnostics.

The ids are stable within the feature, so an output can name the bend or
hole it came from. The proposed order follows the feature order: flanges in
order, then the bends within each flange. It is not a press-brake sequence.

### Diagnostics and their scope

Each diagnostic states its scope:

| Kind | Scope | Finding |
| --- | --- | --- |
| `hole_near_bend` | rule of thumb | A cutout is closer than 2·t + r to a bend zone and may distort |
| `short_leg` | rule of thumb | A leg is shorter than 2·t + r; the real minimum depends on the die opening |
| `tight_radius` | rule of thumb | An inside radius is below the thickness; check the material's minimum |
| `missing_relief` | rule of thumb | An inset flange has no relief and may tear the base |
| `shallow_relief` | rule of thumb | A relief is shallower than r + t |
| `exceeds_stock` | model | The blank does not fit the stock sheet in either orientation |
| `tooling` | needs data | Always present: no press-brake, die, punch or springback data is defined |

None of these diagnostics guarantees machine or process feasibility.

## Developed DXF

`Exporter::developed_sheet_dxf` writes the developed blank of one sheet Part
as a 1:1 DXF in millimeters, centimeters, meters or inches. The code is in
`crates/multicad-model/src/export/sheet_dxf.rs`, separate from the planar
panel DXF.

The exporter works in three steps:

1. It evaluates the document afresh at the given revision.
2. It unfolds the Part.
3. It encodes the `DevelopedPattern`.

A failed evaluation or unfolding returns an error and no bytes. The result
carries the source stamp. `SheetDxf::check_current` refuses bytes made from
an older or different source, and the MCP tool runs that check before
writing.

| Layer | Content | Cut |
| --- | --- | --- |
| `CUT` | The closed outer contour, relief notches included, as an `LWPOLYLINE` with exact arc bulges | yes |
| `CUT_INNER` | Closed openings: cutouts and base holes | yes |
| `BEND_UP` | `LINE` center lines of bends toward the material side | no |
| `BEND_DOWN` | `LINE` center lines of bends away from it | no |
| `DRILL` | `POINT` at each circular cutout center | no |
| `LABEL` | `TEXT` naming each bend and drill point, and the part | no |
| `WELD` | Marked flange ends and free edges | no |
| `ETCH_FRONT`, `ETCH_BACK` | Sketch strokes on the selected side of the sheet | no |

The labels carry the source ids from the pattern:

- a bend reads `flange.<i>.bend.<j> UP|DOWN <angle> R<radius> #<order>`;
- a drill point reads `cutout.<i> D<diameter>`;
- the part label holds the name, thickness, K-factor and feature id.

Layer names are configurable but must be distinct. The file contains no
nesting, kerf, tool offset or machine-specific data.

The [test](../../crates/multicad-model/tests/sheet_dxf.rs) reopens the files
with the independent `dxf` reader. It compares them with the editable part's
unfolding:

- the contour areas, including openings and reliefs;
- the bend lines by direction;
- the drill points and the labels for every id.

The test also covers:

- inch scaling;
- regeneration after a K-factor and direction edit;
- stale receipts;
- refusals: touching flanges in a candidate document, a non-sheet entity,
  and clashing layer names.

## Converting a solid

`Model::analyze_sheet_conversion` checks whether a Part's current solid is
one constant-thickness plate:

- the largest planar face and one opposite face of equal area at a
  constant distance;
- every other planar face perpendicular to them;
- curved faces only as side walls through the thickness (holes, rounded
  outline corners), whose area centroid lies at mid-thickness;
- a volume equal to the base area times the thickness;
- a thickness matching the sheet stock, when one is given.

The stationary face is the side facing away from +Z (then +Y, then +X).
Its exact loops become the captured contour base.

Anything else is refused with findings that name the measurement:

- inclined faces (chamfers, drafts);
- faces at an intermediate depth (pockets, steps);
- split or stepped plates;
- a thickness that differs from the stock;
- curved faces that are not through-thickness side walls. These are
  reported as bend or rounded regions, with their centers.

`sheet_metal::prepare_conversion` and the MCP `convert_to_sheet` tool create
the sheet Part from a convertible solid. A refused conversion changes
nothing.

## Mark welds and laser artwork

Select the applied sheet and choose **Model → Metal → Welds & etching**.
Mark the start, end or free edge of a flange. The colored seam follows the
edge through the bends in 3D and appears on the developed blank. This
records welding intent. It adds no filler and does not join bodies or
calculate weld strength.

Choose **Front**, **Back** or both for each sketch. Front is the material
side, back is the datum side. Keep the strokes of each sketch on one flat
region of the folded part, clear of openings, edges and bend zones. Open
strokes and closed outlines work. Construction geometry stays out. Edit
the original sketch to change the artwork.

Open the flat pattern and use **Flat pattern DXF** to review all layers
together. For laser work choose the **Etch front** or **Etch back** DXF for
each marked face. Each file shows that flat face as viewed from outside,
including its outline and openings on a non-cutting `REFERENCE` layer.
The back view accounts for the change in viewing direction. Check text
orientation, line widths, spacing and the supplier's fill requirements.
Use these face views for post-bend marking. Keep the developed blank for
cutting and bending.

### Configure the part through MCP

- In `set_sheet_forming`, an example flange is
  `{"edge":0,"kind":"s_bend","angle_deg":45,"straight":{"value":1,"unit":"mm"},"length":{"value":15,"unit":"mm"}}`.
  For relief, also specify `start_inset`, `end_inset`, `relief_width`
  and `relief_depth` as lengths. Check the actual offset with `sheet_edges`.
- Call `set_sheet_marks` with the current `expected_revision`, sheet
  `feature` and either or both arrays, for example
  `"welds":[{"flange":0,"seam":"start"}]` and
  `"etchings":[{"sketch":"<sketch-id>","side":"front"}]`.
  Seam choices are `start`, `end` and `tip`. An omitted array keeps its
  entries. An empty array clears them. Read back `marks` with `sheet_metal`.
- For each `set_sheet_fasteners` pattern choose `kind` from `threaded_stud`,
  `spacer_stud` or `threaded_nut` and `attachment` from `spot_weld`,
  `press_fit` or `rivet`. Include `thread`, `body_diameter`, `height` and
  `points_mm`. Specify `length` for studs, `hole_diameter` for a mechanical
  mount and `upset_height` for a rivet. Review with `sheet_hardware`.
- Call `export_sheet_etch` with `expected_revision`, `part`, `side`
  (`front` or `back`) and `file_name` ending in `.dxf`. Omit `flange`
  for the base or pass the zero-based flange index for a leg.

## Access

- **Window.** Model → Metal → **Sheet part / flanges**. The form
  places a rectangular base sheet from sheet stock, with an optional
  reversed side, radius and K-factor overrides, and a bend, hem, jog or
  S bend on each edge. Preview builds the native solid and
  Apply commits it. Opening an applied sheet part edits it in place and
  selects its first flange.
  Sketch-region or converted bases, flanges the form cannot show and
  cutouts are kept unchanged.
  - While the form edits a rectangle base, the 3D viewer draws the base
    outline with numbered edges and highlights the edge under the pointer.
    Clicking an edge adds its flange or selects it; part selection is off
    while the form is open.
  - The selected flange shows its guide, its bend label (angle, direction,
    inside radius) and its leg length. A handle at the leg end flips it up
    or down. A caption states the thickness, radius and K-factor with
    their sources.
  - The Inspector shows a clickable numbered edge diagram, expands the
    selected flange's values and summarizes the others. Pre-check findings
    are listed and their edges drawn in red in both views.
  - The viewer and the Inspector edit the same rows, so both produce the
    same checked transaction.
  - **Bend relief** suggests a rectangular notch one thickness wide
    (limited by the available gap) and one thickness plus the inside radius
    deep. Adjust these values or use **Separate end gaps** and set one gap
    to zero to leave that end flush.
  - **Attached fasteners** edits mounting patterns on the base or leg.
- **MCP.** `create_sheet_stock`, `set_sheet_part`, `set_sheet_forming`,
  `sheet_edges`,
  `set_sheet_fasteners`, `sheet_hardware`, `set_sheet_marks`,
  `convert_to_sheet`, `sheet_metal`, `unfold_sheet`, `export_sheet_dxf`
  and `export_sheet_etch`. See above for STEP export sets.

## Limits

- **Flange placement.**
  - Flanges sit on base edges only. There are no flanges on flange edges,
    no edge chains in one flange and no miter or closed corners. Corners
    are open gaps set by insets.
  - The edge is referenced by its index in the base outer loop. A sketch
    edit that reorders a profile's edges moves the flange. This is not yet
    a persistent geometry reference (CAD-55).
- **Missing forming features.** There are no rip or seam features on
  converted closed shapes, no sketched or contour flanges, no louvres or
  formed features, and no punch tool library.
- **Hardware.**
  - Hardware represents nominal envelopes. Threads, press-fit serrations
    and weld beads are omitted.
  - Hardware attaches at pattern points, not at selected faces or axes of
    other parts. Hardware cannot yet be aligned to a mating part.
  - Built-in screws cover M3–M6 only.
  - There are no catalogue libraries; inserts are entered with their
    source.
- **Bend allowance.** Bend allowance uses the K-factor model only. There are
  no bend tables or bend deduction data.
- **Conversion.** Only flat plates convert. Bent solids are recognized as
  having curved bend regions but are not developed; rebuild them as sheet
  parts. The captured contour does not follow later edits of the source
  Part.
- **Window.** The form places rectangle bases only. Sketch-region bases and
  conversion are available through MCP and the core API.
- **Sheet size.** The stock sheet size is recorded but not yet checked
  against the flat pattern.
