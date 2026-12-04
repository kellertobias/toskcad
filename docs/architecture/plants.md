<!-- Kind: reference; Audience: native CAD and drawing maintainers; Purpose: explain planting source and output contracts; Non-goals: botanical advice, growth simulation or human visual acceptance. -->
# Trees, shrubs and planting plans

In Model → Architecture → Landscaping, open Add Planting and choose Generic tree or Generic shrub. Change its dimensions, click a position in the 2D plan or 3D view, then Apply. Placement settings include the name, elevation, rotation, size meaning, and an optional plan label. Use Edit planting to resize or move an existing instance. Cancel discards the candidate.

The generic tree defaults to 6 m height and 4 m canopy spread. Its trunk diameter and the clearance from ground to crown are editable. Root-space diameter and depth define a planning envelope below the tree. The shrub defaults to 0.8 m height and 1 m spread. Both presets represent generic planning sizes. Placement settings distinguish planned mature size from current size.

## One retained definition

`architecture.plant_template` schema 1 identifies a symbol component, its length parameters, and its authored plan sketch. Tree templates can add parameters for trunk diameter, crown clearance, root-space diameter, and depth. The symbol pin captures and remaps the model, parameters, and sketch together. `architecture.plant_instance` schema 1 refers to the symbol ownership record and stores size meaning, optional label, and plan visibility. Duplicate owners, mismatched links, non-plant targets, and invalid labels are rejected.

Projects containing direct or embedded planting sources require `architecture.plant.1`. A tree template with the additional dimension parameters requires `architecture.plant_tree.1`. The bundled presets and Add Planting use the same definition pins. Existing occurrences retain their pinned source and available inputs when reopened.

## Drawing policy

A horizontal top projection draws the solved plan at the plant's current pose. Tree branches and shrub foliage clusters distinguish the symbols. The outer circle is the actual canopy or spread. A 4 m canopy prints as 40 mm at 1:100 and 80 mm at 1:50. A 1 m shrub prints as 10 mm and 20 mm at those scales. Tree root space appears as a separate dashed footprint in plan and extends below ground in 3D.

Plan symbols replace canopy/trunk hidden-line projection. Transparent outlines are appended after building and path geometry in stable instance order, with 0.18 mm paper strokes in PDF/SVG and the native canvas. Drawing DXF retains the `VIEW_VISIBLE` role layer for downstream plot styling. A crown above the architectural plan cut remains represented. Optional labels use 3.5 mm paper text through the common page renderer and native canvas. SVG, PDF and drawing DXF consume that same checked page geometry. Hiding a planting footprint does not hide the physical envelope in sections or elevations. Tilted plants, bottom views and physical sections retain normal solid projection.

The canopy-spread convention follows the scale-planning principle described in the University of Florida's [Drawing a Planting Plan](https://ask.ifas.ufl.edu/publication/EP456). The generic geometry and circles are authored in this repository; no illustration or botanical catalog is copied.

## Developer evidence

`planting_review` generates a native garden project and pages at 1:100 and 1:50. `planting_exports` independently checks PDF and drawing DXF geometry at both scales. Core, model, MCP, and UI tests cover transactions, exact vectors, visibility, pose, pins, and history. See [the ownership decision](0027-linked-planting-symbols.md) and [the native checkpoint](../verification/planting-2026-11-01.md).
