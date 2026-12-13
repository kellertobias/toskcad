# Screw joints in Wood Joint

CAD-583 proposes a **Screws** choice in Model → Wood Joint. It fastens two
members in their current positions. Keep **Screw pilot** for placing one screw
in a single receiver and **Create or edit pilot holes** for a screw that is
already present. This is a design proposal. The existing model cannot yet
validate a two-member wood screw stack.

## What the user does

1. Select the two members or pick them after opening Wood Joint. Choose
   **Screws**. Show their names and roles in the diagram. A carries the head,
   B receives the thread. **Reverse** swaps the roles and recalculates the
   available entry faces and drilling direction.
2. Pick the outside planar face of A. Show the common footprint where an
   inward normal crosses A and enters B at the contact plane. Highlight both
   occurrences. If several are possible, ask which face on B to use. Keep the
   names visible and explain any invalid selection.
3. Choose a generated wood screw. Show head and shank dimensions, length,
   usable thread and point in a section through its axis. Keep the last
   compatible settings editable. Show a through clearance in A and a blind
   pilot in B, their diameters, pilot depth and remaining floor. Offer a flat
   counterbore in A. Never infer engagement from a stock envelope.
4. Click in the footprint or enter face-local U and V in mm. Add another
   center or define a row by endpoints and count. Distribute centers evenly,
   including both ends for a count above one. A single screw uses the first
   center. Show center numbers, edge distances and spacing. Allow each center
   to be moved or removed. Keep anchors in the selected face frame.
5. Preview all fasteners, holes and the uncut remainder of both members.
   Select any numbered center to inspect the section, grip, usable engagement
   and tip clearance. Hide hardware temporarily to inspect the cuts. Identify
   the member, center and failed check on invalid input. Disable Apply until
   the whole preview is current and valid.
6. Apply once. Reopen the joint to edit screw dimensions, locations and count.
   A deleted center removes its own hardware and cuts. Cancel or a failed
   rebuild leaves the previous revision intact. Undo restores both members
   and the hardware together.

## Proposed first scope

| Pair | Example | Entry rule |
|---|---|---|
| Panel / panel | Cabinet side to shelf edge or two stacked panels | Enter through a broad face of A into a flat edge or face of B. |
| Panel / solid rectangular batten | Back panel to a rail | Allow either head side if both ordered members pass the same checks. |
| Solid rectangular batten / batten | Rail to post | Allow a flat face into the contacting end or side of B. |

Require distinct editable wood occurrences and a nonzero flat contact area.
The axis must cross a continuous thickness of A before reaching B. Reject
gaps, overlapping solids, tangency, hollow profiles, hidden or stale targets,
oblique entry, a third intervening body and any ambiguous shared definition
that would drill other instances. A member can take multiple screws. Don't
silently trim, align or move it. Material suitability and load capacity are
outside this geometric check.

## Reuse and required changes

- [JointPanel](../../crates/multicad-ui/src/modeling/joint.rs) already provides
  named pairs, a schematic chooser, face picking and a shared preview cycle.
  Route Screws to its own typed request. A panel seam edit currently changes
  only the joint kind and cannot own hardware or placement rows.
- [Screw connection](../../crates/multicad-ui/src/modeling/screw_connection.rs)
  supplies the generated wood screw editor, normal axis, axis section and
  receiving-hole fields. Its first DirectWood receiver defaults to a 4 mm
  diameter, 14 mm depth and 1 mm floor. These are form defaults only. Bind
  pilot and clearance by member role, independent of selection order.
- [DirectWood contact](../../crates/multicad-model/src/screw_connections/rust/wood.rs)
  currently requires one generated screw, one blind receiver and zero grip
  and station. It permits a flat seat. The direct mode hides additional
  receivers. Showing that control alone would fail the contact check. Preserve the existing one-body path.
  Add an explicit two-member check. Compute grip from head bearing to the
  interface, carry the axis to B and evaluate usable thread inside B alone.
  Verify head bearing, through clearance, wall, pilot floor, tip clearance,
  minimum engagement, center spacing and collisions with all other geometry.
  Exempt only the verified thread bite. Reject conical seats, washers, inserts
  and unverified library envelopes for this first version.
- [The existing contact source](../../crates/multicad-kernel/src/geometry/orthogonal_body.rs)
  expects exactly one pocket. The blind cutter also rejects prior curved
  cuts. For a row, build on the [multi-cut stock operation](../../crates/multicad-kernel/src/geometry/orthogonal_body/pockets.rs)
  and keep the origin of each cut. Match each center to its own pilot on
  the final body and check the surrounding stock against the other holes.
  Validate the final producer of each member once for the group. Requiring
  each intermediate drill to remain the final producer would reject a row.
- [Pilot transfer](../../crates/multicad-ui/src/transfer/controller.rs) uses an
  existing screw axis and a chosen receiver. Reuse its occurrence selection
  and [axis resolution](../../crates/multicad-model/src/transfer_sources.rs)
  for existing hardware. A transferred hole supplies no new hardware or
  contact proof. Keep that command separate to avoid duplicate screws.
- Persist one canonical request with both occurrence paths, upstream face
  references, screw settings and stable center IDs. Prepare all holes in
  sequence against the updated body of each member. Validate the final
  solids before committing one transaction shared by UI, command line and
  MCP. Report one hardware occurrence per center in the bill of materials.
  Changing the source face must either resolve to the original reference or
  request repair.

## Verification for implementation

Exercise every row above in both directions. Check one center and a row,
a flat seat, a moved endpoint and a removed center. Probe both machined
solids, count hardware and compare after save, reopen, edit, undo and redo.
Reject a short screw, breakthrough, insufficient wall, overlapping holes,
a missed receiver, stale geometry and a failed final center without partial
writes. Keep the existing single pilot and transferred pilot tests green.
