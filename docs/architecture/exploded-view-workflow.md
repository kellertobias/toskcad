# Exploded views for assembly instructions

CAD-586 · Proposal for product-owner review

## What the reader needs to see

In a cabinet drawing, the installer needs to see which runner goes on which
side, where each screw enters and how many identical fasteners to collect.
The drawer can stay together while the installer fits it to the runners.
A service illustration might show only the drawer and its fixings pulled
forward, leaving the cabinet assembled for orientation.

Prioritize a readable assembly sheet with numbered parts and a matching
parts list. A second sheet can show a service detail without rearranging
the first one. Neither picture describes the actual travel of a drawer.

## Where to start

Start in **Drawings → Exploded view**. Let the user arrange parts in
3D, save that arrangement by name and place one or more views of it on a
sheet. Keep the existing drawing and page tree on the left. The inspector
shows the included parts hierarchy, arrangement settings and step list.

Keep Motion for relationships and poses. Keep the Model screw stack for
inspecting one connection. CAD-585 retired the temporary radial spread
control. Uniformly scattering every part obscures which fasteners belong
together and leaves the user without a reusable illustration.

## Create a view

1. Choose the assembly, a starting pose and the parts to show. Start with
   the assembled pose. Name the view, for example **Drawer installation**.
2. Select the cabinet as the stationary reference. Select a drawer in the
   hierarchy or the 3D view. Highlight the same instance in both places.
   Moving a group keeps its children together. Selecting one runner moves
   only that occurrence, even if both runners use the same part.
3. Drag the drawer forward along an axis. Offer an exact distance for users
   who need it. Let the user choose a face normal or edge direction, reverse
   the arrow and toggle a guide line back to the installed position.
4. Add a step for the runners. Pull the screws out along their own axes as
   a set. Show the previous and current arrangements side by side or toggle
   between them. The steps describe the illustration, without simulating
   collisions or promising an installation path.
5. Choose an orientation, check overlapping silhouettes and save. Place the
   view at a sheet scale. Add balloons tied to the parts list. Repeated
   screws share an item number and retain the correct quantity. Use the
   same arrangement and guide lines in the saved drawing and PDF.

## Edit, reuse and recover

Double-click a placed view or choose **Edit arrangement** from the inspector.
Name the other sheets that reuse it before saving. Choose **Make independent**
to change just this placement. Reorder, rename or remove steps, change group
membership and offsets, or reset selected parts to their assembled position.
Keep scale, page location and annotation placement local to each sheet.

Preview affects only the illustration. Cancel restores the previous picture.
Save updates linked views together and supports undo. No action here changes
assembly constraints, named poses, cut lengths, hardware counts, interference
results or the manufactured model.

After a model change, update still-valid parts. Mark a removed occurrence
by name in its step and flag the affected balloons. Offer to replace the
missing occurrence or remove the step. Warn before printing an unresolved
view. Never substitute a picture of the assembled model.

## Review questions

- Should users start in Drawings or create a reusable illustration while
  looking at the model?
- Should the first release prioritize assembly sheets, service steps or
  presentation images?

This proposal awaits the owner's choice. It leaves implementation decisions
open. Existing files can refer to an exploded drawing source, but that
reference alone cannot produce a drawing or PDF today.
