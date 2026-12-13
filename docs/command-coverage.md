# Command coverage

Generated with `cargo run --locked -p multicad-ui --example command_coverage`. The table lists every registry token and manual topic. The values column records whether the command accepts arguments. A launcher alone does not establish a complete keyboard workflow.

| ID | Workspace | Values | Syntax | Selection |
|---|---|---|---|---|
| Drawings | Shared | No | `Drawings` |  |
| Export | Project | No | `Export` |  |
| Model | Shared | No | `Model` |  |
| Parameters | Shared | No | `Parameters` |  |
| Simulation | Shared | No | `Simulation` |  |
| [abort-sketch](../website/manual.html#feature-abort-sketch) | Shared | No | `abort-sketch` |  |
| [add-to-library](../website/manual.html#feature-add-to-library) | Project | — | Manual topic | |
| [align](../website/manual.html#feature-align) | Model | No | `align-body (select one moving object, choose source and target anchors, then Preview and Apply)` | Select one current native Part or Instance. Anchors need exact named face frames, line/circle/plane axes, vertices or explicit datums. |
| [appearance](../website/manual.html#feature-appearance) | Project | No | `appearance` |  |
| [apply](../website/manual.html#feature-apply) | Project | No | `apply` |  |
| [arc](../website/manual.html#feature-arc) | Sketch | Yes | `arc <cx> <cy> <sx> <sy> <ex> <ey> [cw] (mm)` | Open an editable sketch. |
| [architecture-back](../website/manual.html#feature-architecture-back) | Model | No | `architecture-back` |  |
| [architecture-electrical](../website/manual.html#feature-architecture-electrical) | Model | No | `architecture-electrical` |  |
| [architecture-furniture](../website/manual.html#feature-architecture-furniture) | Model | No | `architecture-furniture` |  |
| [architecture-heating](../website/manual.html#feature-architecture-heating) | Model | No | `architecture-heating` |  |
| [architecture-landscaping](../website/manual.html#feature-architecture-landscaping) | Model | No | `architecture-landscaping` |  |
| [architecture-water](../website/manual.html#feature-architecture-water) | Model | No | `architecture-water` |  |
| [batten](../website/manual.html#feature-batten) | Model | No | `batten` | Requires native modeling, profile stock defined in Project → Materials and no pending edits. Members follow straight sketch lines or point pairs. |
| [blender](../website/manual.html#feature-blender) | Project | No | `blender` |  |
| [boolean](../website/manual.html#feature-boolean) | Shared | No | `boolean (choose separate targets and tools in the Inspector, then Preview and Apply)` | Requires at least two current native bodies and no pending edits. Targets and tools are chosen explicitly. |
| [boolean-intersect](../website/manual.html#feature-boolean-intersect) | Model | No | `boolean-intersect` | Requires at least two current native bodies and no pending edits. Targets and tools are chosen explicitly. |
| [boolean-join](../website/manual.html#feature-boolean-join) | Model | No | `boolean-join` | Requires at least two current native bodies and no pending edits. Targets and tools are chosen explicitly. |
| [boolean-subtract](../website/manual.html#feature-boolean-subtract) | Model | No | `boolean-subtract` | Requires at least two current native bodies and no pending edits. Targets and tools are chosen explicitly. |
| [box](../website/manual.html#feature-box) | Model | Yes | `box X Y Z WIDTH LENGTH HEIGHT [xy\|xz\|yz] [ROTATION] [UNIT]` | Requires native modeling and no pending edits. A sketch is not required. |
| [cabinet](../website/manual.html#feature-cabinet) | Model | No | `cabinet (set outside width, floor-to-top height, depth and toe clearance, then add individual shelves and choose fixed joinery or System 32 support; Preview and Apply)` | Requires native modeling, panel stock defined in Project → Materials and no pending edits. Carcass panels are edited through their carcass. |
| camera | Shared | Yes | `camera front\|back\|left\|right\|top\|bottom\|home\|fit\|orbit YAW PITCH\|pan DX DY\|zoom FACTOR` |  |
| [camera-navigation](../website/manual.html#feature-camera-navigation) | Model | — | Manual topic | |
| choose | Shared | Yes | `choose MENU = OPTION` |  |
| [circle](../website/manual.html#feature-circle) | Sketch | Yes | `circle <cx> <cy> <radius> (mm)` | Open an editable sketch. |
| [circle-three](../website/manual.html#feature-circle-three) | Sketch | Yes | `circle3 <x1> <y1> <x2> <y2> <x3> <y3> (three points on the circle, mm)` | Open an editable sketch. |
| [circle-two-radius](../website/manual.html#feature-circle-two-radius) | Sketch | Yes | `circle2 <x1> <y1> <x2> <y2> <radius> [right] (two points on the circle; center left of 1→2 unless 'right', mm)` | Open an editable sketch. |
| [close-project](../website/manual.html#feature-close-project) | Shared | No | `close-project` |  |
| [command-line](../website/manual.html#feature-command-line) | Model | — | Manual topic | |
| commands | Shared | Yes | `commands [FILTER]` |  |
| constrain | Shared | Yes | `constrain TYPE [VALUE [UNIT]] \| value NUMBER [UNIT] \| remove` | Pick points or curves in order. Fix, coincident, horizontal, vertical, parallel, perpendicular, tangent, equal, symmetry, distance, length, radius, diameter or angle. Use mm or deg by default. Preview, apply or discard. |
| [constraints](../website/manual.html#feature-constraints) | Sketch | — | Manual topic | |
| [construction](../website/manual.html#feature-construction) | Sketch | No | `construction` |  |
| controls | Shared | Yes | `controls [FILTER]` |  |
| [cope](../website/manual.html#feature-cope) | Model | No | `cope (choose miter, butt or cope, the two members and a gap in the Inspector; Preview and Apply)` | Requires native modeling, two weldment members and no pending edits. Cuts are derived from both members; unsupported joints are refused with a reason. |
| [create-assembly](../website/manual.html#feature-create-assembly) | Shared | No | `Create assembly` |  |
| [cut-list](../website/manual.html#feature-cut-list) | Model | No | `cut-list` |  |
| [cylinder](../website/manual.html#feature-cylinder) | Model | Yes | `cylinder X Y Z RADIUS HEIGHT [xy\|xz\|yz] [ROTATION] [UNIT]` | Requires native modeling and no pending edits. A sketch is not required. |
| [delete](../website/manual.html#feature-delete) | Sketch | No | `delete` |  |
| [dimension](../website/manual.html#feature-dimension) | Sketch | Yes | `dim [VALUE [UNIT]]` | Select a curve in the active sketch. |
| [discard](../website/manual.html#feature-discard) | Project | No | `discard` |  |
| [domino](../website/manual.html#feature-domino) | Model | No | `domino (select or click the two mating panels, set the tenon, spacing, mortise depths and fits in the Inspector, then Preview and Apply)` | Requires two rectangular panels where one panel's edge lies flat on the other's face, and no pending edits. Modeled mortises and tenons, not toolpaths or a machine compatibility claim. |
| [door](../website/manual.html#feature-door) | Model | No | `door / window-tool (click a wall face in the viewport or choose the wall, segment and offset, pick or define a type in the Inspector, then Preview and Apply)` | Requires an existing wall, native modeling and no pending edits. Places one opening of a reusable type at a segment offset; misfitting, top-reaching or overlapping openings are refused. Reopen an existing opening from the same tool to edit or remove it. |
| [draft](../website/manual.html#feature-draft) | Model | No | `choose explicit source geometry and controls in the Inspector, then Preview and Apply` | Choose one current Part definition. Linked Instances follow its editable source; face-based tools capture native geometry explicitly. Patterns create a compound Part. |
| [draft-arc](../website/manual.html#feature-draft-arc) | Drawings | No | `draft-arc` |  |
| [draft-circle](../website/manual.html#feature-draft-circle) | Drawings | No | `draft-circle` |  |
| [draft-dimension](../website/manual.html#feature-draft-dimension) | Drawings | No | `draft-dimension` |  |
| [draft-hatch](../website/manual.html#feature-draft-hatch) | Drawings | No | `draft-hatch` |  |
| [draft-line](../website/manual.html#feature-draft-line) | Drawings | No | `draft-line` |  |
| [drawing-add-view](../website/manual.html#feature-drawing-add-view) | Drawings | No | `drawing-add-view` |  |
| [drawing-detail](../website/manual.html#feature-drawing-detail) | Drawings | No | `drawing-detail` |  |
| [drawing-dimension](../website/manual.html#feature-drawing-dimension) | Drawings | No | `drawing-dimension` |  |
| [drawing-guide](../website/manual.html#feature-drawing-guide) | Model | No | `drawing-guide (choose a floor plan, section or elevation and its view settings)` | Requires native modeling and no pending edits. A floor plan guide needs at least one level. |
| [drawing-leader](../website/manual.html#feature-drawing-leader) | Drawings | No | `drawing-leader` |  |
| [drawing-new](../website/manual.html#feature-drawing-new) | Drawings | No | `drawing-new` |  |
| [drawing-note](../website/manual.html#feature-drawing-note) | Drawings | No | `drawing-note` |  |
| [drawing-pdf](../website/manual.html#feature-drawing-pdf) | Drawings | No | `drawing-pdf` |  |
| [drawing-projection](../website/manual.html#feature-drawing-projection) | Drawings | No | `drawing-projection` |  |
| [drawing-schedule](../website/manual.html#feature-drawing-schedule) | Drawings | No | `drawing-schedule` |  |
| [drawing-section](../website/manual.html#feature-drawing-section) | Drawings | No | `drawing-section` |  |
| [drawing-standard-views](../website/manual.html#feature-drawing-standard-views) | Drawings | No | `drawing-standard-views` |  |
| [drawing-table](../website/manual.html#feature-drawing-table) | Drawings | No | `drawing-table` |  |
| [drawings](../website/manual.html#feature-drawings) | Drawings | — | Manual topic | |
| [drill](../website/manual.html#feature-drill) | Model | No | `drill` | Requires rectangular panels and no pending edits. Cuts are modeled geometry, not CNC toolpaths. |
| [duplicate](../website/manual.html#feature-duplicate) | Model | No | `duplicate` |  |
| [edge-treatment](../website/manual.html#feature-edge-treatment) | Model | No | `edge-treatment (choose Part edges, a Fillet radius or Chamfer distances/angle and explicit adjacent faces, then Preview and Apply)` | Select native edges of one Part definition. Sided Chamfer distances/angles use explicit adjacent face captures. Linked Instances follow the definition. |
| edit-feature | Shared | Yes | `edit-feature NAME_OR_ID` |  |
| [equipment](../website/manual.html#feature-equipment) | Model | No | `equipment (choose a catalog preset, set dimensions and floor, then place, Preview and Apply)` | Requires native modeling and no pending edits. Generic apartment equipment uses explicit floor, wall and ceiling references. |
| [equipment-bathtub](../website/manual.html#feature-equipment-bathtub) | Model | No | `equipment-bathtub` |  |
| [equipment-ceiling-luminaire](../website/manual.html#feature-equipment-ceiling-luminaire) | Model | No | `equipment-ceiling-luminaire` |  |
| [equipment-cooker-oven](../website/manual.html#feature-equipment-cooker-oven) | Model | No | `equipment-cooker-oven` |  |
| [equipment-cooktop](../website/manual.html#feature-equipment-cooktop) | Model | No | `equipment-cooktop` |  |
| [equipment-data-outlet-rj45](../website/manual.html#feature-equipment-data-outlet-rj45) | Model | No | `equipment-data-outlet-rj45` |  |
| [equipment-dishwasher](../website/manual.html#feature-equipment-dishwasher) | Model | No | `equipment-dishwasher` |  |
| [equipment-double-power-outlet-type-f](../website/manual.html#feature-equipment-double-power-outlet-type-f) | Model | No | `equipment-double-power-outlet-type-f` |  |
| [equipment-dryer](../website/manual.html#feature-equipment-dryer) | Model | No | `equipment-dryer` |  |
| [equipment-junction-box](../website/manual.html#feature-equipment-junction-box) | Model | No | `equipment-junction-box` |  |
| [equipment-kitchen-sink](../website/manual.html#feature-equipment-kitchen-sink) | Model | No | `equipment-kitchen-sink` |  |
| [equipment-lamp-holder-e27](../website/manual.html#feature-equipment-lamp-holder-e27) | Model | No | `equipment-lamp-holder-e27` |  |
| [equipment-power-outlet-type-f](../website/manual.html#feature-equipment-power-outlet-type-f) | Model | No | `equipment-power-outlet-type-f` |  |
| [equipment-radiator](../website/manual.html#feature-equipment-radiator) | Model | No | `equipment-radiator` |  |
| [equipment-refrigerator](../website/manual.html#feature-equipment-refrigerator) | Model | No | `equipment-refrigerator` |  |
| [equipment-shower](../website/manual.html#feature-equipment-shower) | Model | No | `equipment-shower` |  |
| [equipment-switch](../website/manual.html#feature-equipment-switch) | Model | No | `equipment-switch` |  |
| [equipment-toilet](../website/manual.html#feature-equipment-toilet) | Model | No | `equipment-toilet` |  |
| [equipment-triple-power-outlet-type-f](../website/manual.html#feature-equipment-triple-power-outlet-type-f) | Model | No | `equipment-triple-power-outlet-type-f` |  |
| [equipment-tv-antenna-outlet](../website/manual.html#feature-equipment-tv-antenna-outlet) | Model | No | `equipment-tv-antenna-outlet` |  |
| [equipment-wall-luminaire](../website/manual.html#feature-equipment-wall-luminaire) | Model | No | `equipment-wall-luminaire` |  |
| [equipment-washbasin](../website/manual.html#feature-equipment-washbasin) | Model | No | `equipment-washbasin` |  |
| [equipment-washing-machine](../website/manual.html#feature-equipment-washing-machine) | Model | No | `equipment-washing-machine` |  |
| [examples](../website/manual.html#feature-examples) | Shared | No | `examples` |  |
| [export](../website/manual.html#feature-export) | Export | — | Manual topic | |
| [export-3mf](../website/manual.html#feature-export-3mf) | Export | — | Manual topic | |
| [export-cancel](../website/manual.html#feature-export-cancel) | Project | No | `export-cancel` |  |
| [export-drawing-dxf](../website/manual.html#feature-export-drawing-dxf) | Export | — | Manual topic | |
| [export-glb](../website/manual.html#feature-export-glb) | Export | — | Manual topic | |
| [export-obj](../website/manual.html#feature-export-obj) | Export | — | Manual topic | |
| [export-pdf](../website/manual.html#feature-export-pdf) | Export | — | Manual topic | |
| [export-planar-dxf](../website/manual.html#feature-export-planar-dxf) | Export | — | Manual topic | |
| [export-preview](../website/manual.html#feature-export-preview) | Project | No | `export-preview` |  |
| [export-run](../website/manual.html#feature-export-run) | Project | Yes | `export-run [ABSOLUTE_DIRECTORY]` |  |
| [export-schedule-csv](../website/manual.html#feature-export-schedule-csv) | Project | Yes | `export-schedule-csv [ABSOLUTE_CSV_PATH]` |  |
| [export-set](../website/manual.html#feature-export-set) | Project | No | `export-set` |  |
| [export-set-discard](../website/manual.html#feature-export-set-discard) | Project | No | `export-set-discard` |  |
| [export-set-save](../website/manual.html#feature-export-set-save) | Project | No | `export-set-save` |  |
| [export-step](../website/manual.html#feature-export-step) | Export | — | Manual topic | |
| [export-stl](../website/manual.html#feature-export-stl) | Export | — | Manual topic | |
| [extrude](../website/manual.html#feature-extrude) | Model | No | `extrude (select closed sketch areas, open the controls, then Preview and Apply)` | Select current closed areas in a sketch and finish pending edits. Native modeling must be available. |
| [fastener](../website/manual.html#feature-fastener) | Model | No | `fastener` |  |
| [fdm-bridge](../website/manual.html#feature-fdm-bridge) | Model | No | `fdm-bridge (pick two surface anchors on one or two Parts; set bar width and thickness; Preview and Apply)` | Requires native modeling, a finished Part and no pending edits. Each aid is its own Part; the finished Part is not changed. No slicer, support generation or G-code. |
| [fdm-support](../website/manual.html#feature-fdm-support) | Model | No | `fdm-support (pick an underside footprint; set footprint size, base and top gap; Preview derives height before Apply)` | Requires native modeling, a finished Part and no pending edits. Each aid is its own Part; the finished Part is not changed. No slicer, support generation or G-code. |
| [fence](../website/manual.html#feature-fence) | Model | No | `fence (choose or define a post and infill construction, draw the run in the viewport, then Preview and Apply)` | Requires native modeling, project materials and no pending edits. Draw a flat open or closed run; Preview checks each post and infill member. |
| [finish-curve](../website/manual.html#feature-finish-curve) | Shared | No | `finish-curve` |  |
| [finish-sketch](../website/manual.html#feature-finish-sketch) | Shared | No | `finish-sketch` |  |
| [flat](../website/manual.html#feature-flat) | Shared | No | `flat` |  |
| [floor-slab](../website/manual.html#feature-floor-slab) | Model | No | `floor-slab (choose a level and draw or reuse a room outline)` | Requires native modeling, an existing level and no pending edits. |
| [gear](../website/manual.html#feature-gear) | Model | No | `gear (choose family, module system, teeth, bore and clearance in the Inspector; Preview and Apply)` | Requires native modeling and no pending edits. Supports unshifted external spur, helical, continuous herringbone and gapped double-helical gears. |
| [groove](../website/manual.html#feature-groove) | Model | No | `groove` | Requires rectangular panels and no pending edits. Cuts are modeled geometry, not CNC toolpaths. |
| help | Shared | Yes | `help COMMAND` |  |
| [import](../website/manual.html#feature-import) | Shared | No | `import` |  |
| [import-artwork](../website/manual.html#feature-import-artwork) | Shared | No | `import-artwork` |  |
| [import-kicad](../website/manual.html#feature-import-kicad) | Shared | No | `import-kicad` |  |
| [import-source](../website/manual.html#feature-import-source) | Shared | No | `import-source` |  |
| [import-step](../website/manual.html#feature-import-step) | Shared | No | `import-step` |  |
| [import-update](../website/manual.html#feature-import-update) | Shared | No | `import-update` |  |
| [interference](../website/manual.html#feature-interference) | Simulation | No | `Interference / Clearance` |  |
| [intersect-reference](../website/manual.html#feature-intersect-reference) | Sketch | No | `intersect-reference` |  |
| [joint](../website/manual.html#feature-joint) | Model | No | `joint (select battens or choose panel pairs in the Inspector, choose an applicable joint, then Preview and Apply)` | Requires solid rectangular battens or compatible rectangular panel pairs, native modeling, and no pending edits. |
| [joint-motion](../website/manual.html#feature-joint-motion) | Simulation | No | `Joint motion` |  |
| [level](../website/manual.html#feature-level) | Model | No | `level (create or edit a level and its elevation, height and slab thickness)` | Requires native modeling and no pending edits. Editing a level rebuilds its hosted geometry. |
| [library](../website/manual.html#feature-library) | Model | No | `library` |  |
| [line](../website/manual.html#feature-line) | Sketch | Yes | `line <x1> <y1> <x2> <y2> (mm)` | Open an editable sketch. |
| list | Shared | Yes | `list projects\|sketches\|parts\|instances\|features\|entities\|constraints\|faces\|edges\|vertices [OWNER]` |  |
| [loft](../website/manual.html#feature-loft) | Model | No | `choose explicit source geometry and controls in the Inspector, then Preview and Apply` | Choose current closed sketch profiles and an explicitly ordered path or section list. Native Preview validates the resulting solid. |
| [machining](../website/manual.html#feature-machining) | Model | No | `machining (choose a machining operation on a panel, or Drill on a solid rectangular batten, pick the face, then Preview and Apply)` | Requires rectangular panels and no pending edits. Cuts are modeled geometry, not CNC toolpaths. |
| [materials](../website/manual.html#feature-materials) | Shared | No | `materials` |  |
| [mcp](../website/manual.html#feature-mcp) | Model | — | Manual topic | |
| [mcp-history](../website/manual.html#feature-mcp-history) | Model | — | Manual topic | |
| [measure](../website/manual.html#feature-measure) | Shared | No | `measure` |  |
| [mechanical-part](../website/manual.html#feature-mechanical-part) | Model | No | `mechanical-part (choose a hardware family, configure dimensions, then Preview and Apply)` | Requires native modeling and no pending edits. Supports washers, hex nuts, machine screws, wood screw envelopes and bearing mounting envelopes. |
| [model](../website/manual.html#feature-model) | Model | — | Manual topic | |
| [model-circular-pattern](../website/manual.html#feature-model-circular-pattern) | Model | No | `choose explicit source geometry and controls in the Inspector, then Preview and Apply` | Choose one current Part definition. Linked Instances follow its editable source; face-based tools capture native geometry explicitly. Patterns create a compound Part. |
| [model-linear-pattern](../website/manual.html#feature-model-linear-pattern) | Model | No | `choose explicit source geometry and controls in the Inspector, then Preview and Apply` | Choose one current Part definition. Linked Instances follow its editable source; face-based tools capture native geometry explicitly. Patterns create a compound Part. |
| [model-mirror](../website/manual.html#feature-model-mirror) | Model | No | `choose explicit source geometry and controls in the Inspector, then Preview and Apply` | Choose one current Part definition. Linked Instances follow its editable source; face-based tools capture native geometry explicitly. Patterns create a compound Part. |
| [model-tree](../website/manual.html#feature-model-tree) | Model | — | Manual topic | |
| [motion](../website/manual.html#feature-motion) | Model | — | Manual topic | |
| [motion-range](../website/manual.html#feature-motion-range) | Simulation | No | `Sample motion range` |  |
| [move](../website/manual.html#feature-move) | Model | No | `place / placed-copy (select Parts or Instances, set world translation and pivot/axis, then Preview and Apply)` | Select 1–128 current native Parts or Instances and finish pending edits. Placement changes use one native-validated transaction. |
| [named-pose](../website/manual.html#feature-named-pose) | Simulation | No | `Named pose` |  |
| [new](../website/manual.html#feature-new) | Shared | No | `new` |  |
| [new-appearance](../website/manual.html#feature-new-appearance) | Project | No | `new-appearance` |  |
| [new-hatch](../website/manual.html#feature-new-hatch) | Project | No | `new-hatch` |  |
| [new-material](../website/manual.html#feature-new-material) | Project | No | `new-material` |  |
| [new-panel-stock](../website/manual.html#feature-new-panel-stock) | Project | No | `new-panel-stock` |  |
| [new-print-stock](../website/manual.html#feature-new-print-stock) | Project | No | `new-print-stock` |  |
| [new-profile-stock](../website/manual.html#feature-new-profile-stock) | Project | No | `new-profile-stock` |  |
| [new-sheet-stock](../website/manual.html#feature-new-sheet-stock) | Project | No | `new-sheet-stock` |  |
| [new-sketch](../website/manual.html#feature-new-sketch) | Shared | Yes | `new-sketch [xy\|xz\|yz]` |  |
| [new-window](../website/manual.html#feature-new-window) | Shared | No | `new-window` |  |
| [open](../website/manual.html#feature-open) | Shared | No | `open` |  |
| open-sketch | Shared | Yes | `open-sketch NAME_OR_ID` |  |
| [page-apply](../website/manual.html#feature-page-apply) | Drawings | No | `page-apply` |  |
| [page-discard](../website/manual.html#feature-page-discard) | Drawings | No | `page-discard` |  |
| [page-duplicate](../website/manual.html#feature-page-duplicate) | Drawings | No | `page-duplicate` |  |
| [page-earlier](../website/manual.html#feature-page-earlier) | Drawings | No | `page-earlier` |  |
| [page-later](../website/manual.html#feature-page-later) | Drawings | No | `page-later` |  |
| [page-remove](../website/manual.html#feature-page-remove) | Drawings | No | `page-remove` |  |
| [page-setup](../website/manual.html#feature-page-setup) | Drawings | No | `page-setup` |  |
| [panel](../website/manual.html#feature-panel) | Model | No | `panel (build a carcass from an envelope or place a rectangular panel from panel stock in the Inspector, then Preview and Apply)` | Requires native modeling, panel stock defined in Project → Materials and no pending edits. Carcass panels are edited through their carcass. |
| [paneling](../website/manual.html#feature-paneling) | Model | No | `paneling (choose panel stock, enter the wall size, preview and apply)` | Choose panel stock and enter the area to cover. Preview checks where panels meet before Apply. |
| [paneling-existing](../website/manual.html#feature-paneling-existing) | Model | No | `paneling-existing (select a panel, then edit its stock layout in 2D)` | Define or edit the stock layout of an existing panel. |
| paper | Shared | Yes | `paper X Y [NOTE TEXT] \| finish \| cancel` |  |
| [parameter](../website/manual.html#feature-parameter) | Shared | Yes | `param NAME UNIT VALUE_OR_EXPRESSION` |  |
| [parameters](../website/manual.html#feature-parameters) | Project | — | Manual topic | |
| path | Shared | Yes | `path X1 Y1 X2 Y2 ... [closed]` |  |
| [pedestal](../website/manual.html#feature-pedestal) | Model | No | `pedestal (choose a level, enter rectangle dimensions or pick a closed sketch outline, then Preview and Apply)` | Requires native modeling, an existing level and no pending edits. |
| pick | Shared | Yes | `pick part\|instance\|sketch\|curve\|point\|constraint NAME_OR_ID [, MORE] or face\|edge\|vertex OWNER ORDINAL[,ORDINAL] or mixed point:1,point:2,curve:3` |  |
| [place-component](../website/manual.html#feature-place-component) | Shared | No | `Place component` |  |
| [place-from-file](../website/manual.html#feature-place-from-file) | Model | No | `place-from-file` |  |
| [place-hardware](../website/manual.html#feature-place-hardware) | Model | No | `place-hardware` |  |
| [place-project](../website/manual.html#feature-place-project) | Model | No | `place-project` |  |
| [placed-copy](../website/manual.html#feature-placed-copy) | Shared | No | `place / placed-copy (select Parts or Instances, set world translation and pivot/axis, then Preview and Apply)` | Select 1–128 current native Parts or Instances and finish pending edits. Placement changes use one native-validated transaction. |
| [plant](../website/manual.html#feature-plant) | Model | No | `plant (choose tree or shrub, click the garden plane, configure height/spread, Preview and Apply)` | Requires native modeling and no pending edits. Place a generic tree or shrub graphically, using one retained source for 3D context and authored plan footprints. |
| [pocket](../website/manual.html#feature-pocket) | Model | No | `pocket` | Requires rectangular panels and no pending edits. Cuts are modeled geometry, not CNC toolpaths. |
| [polyline](../website/manual.html#feature-polyline) | Sketch | Yes | `polyline <x1> <y1> <x2> <y2> ... [closed] (mm)` | Open an editable sketch. |
| press | Shared | Yes | `press LABEL_OR_#ID` |  |
| [preview](../website/manual.html#feature-preview) | Project | No | `preview` |  |
| [print-cancel](../website/manual.html#feature-print-cancel) | Project | No | `print-cancel` |  |
| [print-plate](../website/manual.html#feature-print-plate) | Project | No | `print-plate` |  |
| [print-preview](../website/manual.html#feature-print-preview) | Project | No | `print-preview` |  |
| [print-write](../website/manual.html#feature-print-write) | Project | No | `print-write` |  |
| [profile-connection](../website/manual.html#feature-profile-connection) | Model | No | `profile-connection (choose connector family and two supported profile sites; Preview and Apply)` | Requires current native item Line 8 40 × 40 members. The connector and required hardware must match the selected grooves or end. |
| [project-metadata](../website/manual.html#feature-project-metadata) | Project | — | Manual topic | |
| [project-reference](../website/manual.html#feature-project-reference) | Sketch | No | `project-reference` |  |
| [quick-3mf](../website/manual.html#feature-quick-3mf) | Export | — | Manual topic | |
| [recover-projects](../website/manual.html#feature-recover-projects) | Shared | No | `recover-projects` |  |
| [recovery-snapshot](../website/manual.html#feature-recovery-snapshot) | Shared | No | `recovery-snapshot` |  |
| [rectangle](../website/manual.html#feature-rectangle) | Sketch | Yes | `rect <x1> <y1> <x2> <y2> (mm)` | Open an editable sketch. |
| [rectangle-center](../website/manual.html#feature-rectangle-center) | Sketch | Yes | `rect-center <cx> <cy> <corner-x> <corner-y> (mm)` | Open an editable sketch. |
| [rectangle-center-two](../website/manual.html#feature-rectangle-center-two) | Sketch | Yes | `rect-center2 <cx> <cy> <corner-x> <corner-y> <toward-x> <toward-y> (second corner at the same distance from the center, mm)` | Open an editable sketch. |
| [rectangle-three](../website/manual.html#feature-rectangle-three) | Sketch | Yes | `rect3 <x1> <y1> <x2> <y2> <hx> <hy> (first edge, then a point setting the height, mm)` | Open an editable sketch. |
| [redo](../website/manual.html#feature-redo) | Project | No | `redo` |  |
| [relationship](../website/manual.html#feature-relationship) | Simulation | No | `Relationship` |  |
| [render-view](../website/manual.html#feature-render-view) | Project | No | `render-view` |  |
| [revolve](../website/manual.html#feature-revolve) | Model | No | `revolve (select closed sketch areas, choose an axis in the Inspector, then Preview and Apply)` | Select current closed areas in a sketch and finish pending edits. Native modeling must be available. |
| [save](../website/manual.html#feature-save) | Shared | No | `save` |  |
| [save-as](../website/manual.html#feature-save-as) | Shared | No | `save-as` |  |
| [scale](../website/manual.html#feature-scale) | Model | No | `scale (select Parts or Instances, set positive factors and a pivot, then drag or Preview and Apply)` | Select current native Parts or Instances and finish pending edits. Positive scale factors change exact geometry; an Instance selection affects only that occurrence. |
| [screw-connection](../website/manual.html#feature-screw-connection) | Model | No | `screw-connection (choose mode, hardware stack and real receiving faces; Preview and Apply once)` | Requires current native receiving geometry and complete source-specific hardware/installation inputs; no guessed usable thread or wood point. |
| [service-envelope](../website/manual.html#feature-service-envelope) | Model | No | `service-envelope (choose a Part or Instance and set its clearances)` | Requires an existing Part or Instance, native modeling and no pending edits. |
| set | Shared | Yes | `set FIELD = VALUE` |  |
| [settings](../website/manual.html#feature-settings) | Shared | No | `settings` |  |
| [sheet](../website/manual.html#feature-sheet) | Model | No | `sheet (choose sheet stock, enter dimensions or start with a selected closed sketch area, then Preview and Apply. For a rectangular base, use Add flange afterward.)` | Create a flat sheet from dimensions or a selected closed sketch area. Requires native modeling, sheet stock from Project → Materials and no pending edits. |
| [sheet-flange](../website/manual.html#feature-sheet-flange) | Model | No | `sheet-flange` |  |
| [sheet-page](../website/manual.html#feature-sheet-page) | Drawings | No | `sheet-page` |  |
| [shell](../website/manual.html#feature-shell) | Model | No | `choose explicit source geometry and controls in the Inspector, then Preview and Apply` | Choose one current Part definition. Linked Instances follow its editable source; face-based tools capture native geometry explicitly. Patterns create a compound Part. |
| [shortcuts](../website/manual.html#feature-shortcuts) | Shared | No | `shortcuts` |  |
| [sketch-angle](../website/manual.html#feature-sketch-angle) | Sketch | — | Manual topic | |
| [sketch-chamfer](../website/manual.html#feature-sketch-chamfer) | Sketch | No | `sketch-chamfer: set the setback in the Inspector, then click a corner shared by two lines or arcs` | Open an editable sketch. |
| [sketch-circular-pattern](../website/manual.html#feature-sketch-circular-pattern) | Sketch | No | `Usage: sketch-circular-pattern (opens Circular pattern controls; enter values in the Inspector, then Preview)` | Open an editable sketch. |
| [sketch-coincident](../website/manual.html#feature-sketch-coincident) | Sketch | — | Manual topic | |
| [sketch-diameter](../website/manual.html#feature-sketch-diameter) | Sketch | — | Manual topic | |
| [sketch-distance](../website/manual.html#feature-sketch-distance) | Sketch | — | Manual topic | |
| [sketch-equal](../website/manual.html#feature-sketch-equal) | Sketch | — | Manual topic | |
| [sketch-extend](../website/manual.html#feature-sketch-extend) | Sketch | No | `Usage: sketch-extend (opens Extend controls; enter values in the Inspector, then Preview)` | Open an editable sketch. |
| [sketch-fillet](../website/manual.html#feature-sketch-fillet) | Sketch | No | `sketch-fillet: set the radius in the Inspector, then click a corner shared by two lines or arcs` | Open an editable sketch. |
| [sketch-fix](../website/manual.html#feature-sketch-fix) | Sketch | — | Manual topic | |
| [sketch-horizontal](../website/manual.html#feature-sketch-horizontal) | Sketch | — | Manual topic | |
| [sketch-length](../website/manual.html#feature-sketch-length) | Sketch | — | Manual topic | |
| [sketch-linear-pattern](../website/manual.html#feature-sketch-linear-pattern) | Sketch | No | `Usage: sketch-linear-pattern (opens Linear pattern controls; enter values in the Inspector, then Preview)` | Open an editable sketch. |
| [sketch-mirror](../website/manual.html#feature-sketch-mirror) | Sketch | No | `Usage: sketch-mirror (opens Mirror controls; enter values in the Inspector, then Preview)` | Open an editable sketch. |
| [sketch-move](../website/manual.html#feature-sketch-move) | Sketch | No | `Usage: sketch-move (opens Move controls; enter values in the Inspector, then Preview)` | Open an editable sketch. |
| [sketch-parallel](../website/manual.html#feature-sketch-parallel) | Sketch | — | Manual topic | |
| [sketch-perpendicular](../website/manual.html#feature-sketch-perpendicular) | Sketch | — | Manual topic | |
| [sketch-radius](../website/manual.html#feature-sketch-radius) | Sketch | — | Manual topic | |
| [sketch-rotate](../website/manual.html#feature-sketch-rotate) | Sketch | No | `Usage: sketch-rotate (opens Rotate controls; enter values in the Inspector, then Preview)` | Open an editable sketch. |
| [sketch-select](../website/manual.html#feature-sketch-select) | Sketch | No | `sketch-select` |  |
| [sketch-symmetric](../website/manual.html#feature-sketch-symmetric) | Sketch | — | Manual topic | |
| [sketch-tangent](../website/manual.html#feature-sketch-tangent) | Sketch | — | Manual topic | |
| [sketch-text](../website/manual.html#feature-sketch-text) | Sketch | No | `text: set the string, font, size, anchor and alignment in the Inspector, then click the anchor position` | Open an editable sketch. |
| [sketch-trim](../website/manual.html#feature-sketch-trim) | Sketch | No | `Usage: sketch-trim (opens Trim controls; enter values in the Inspector, then Preview)` | Open an editable sketch. |
| [sketch-vertical](../website/manual.html#feature-sketch-vertical) | Sketch | — | Manual topic | |
| [sphere](../website/manual.html#feature-sphere) | Model | Yes | `sphere X Y Z RADIUS [UNIT]` | Requires native modeling and no pending edits. A sketch is not required. |
| [spline](../website/manual.html#feature-spline) | Sketch | Yes | `spline <x1> <y1> ... <x4> <y4> ... [closed] (cubic control poles, mm)` | Open an editable sketch. |
| [split](../website/manual.html#feature-split) | Model | No | `split (select Targets and a separate model or plane in Splitting tool; Enter changes field, then executes after validation)` | Choose one or more body targets and one separate plane or closed model. Finish pending edits first. Both resulting sides must be nonempty and connected. |
| [stairs](../website/manual.html#feature-stairs) | Model | No | `stairs (choose a level, rise, run, width and risers; Preview and Apply)` | Requires native modeling, an existing level and no pending edits. |
| [surface-structure](../website/manual.html#feature-surface-structure) | Model | No | `surface-structure (pick planar faces, choose a pattern or import a grayscale PNG, then Preview and Apply)` | Requires up to four named planar faces of one current Part and native modeling. |
| [sweep](../website/manual.html#feature-sweep) | Model | No | `choose explicit source geometry and controls in the Inspector, then Preview and Apply` | Choose current closed sketch profiles and an explicitly ordered path or section list. Native Preview validates the resulting solid. |
| [symbol](../website/manual.html#feature-symbol) | Model | No | `symbol` |  |
| [system32](../website/manual.html#feature-system32) | Model | No | `system32 (select cabinet sides or click their inside faces, set rows, pitch, limits, diameter and depth in the Inspector, then Preview and Apply)` | Requires rectangular panels and no pending edits. Rows are blind holes on each panel's inside face; settings are project choices, not a hardware compatibility claim. |
| [text](../website/manual.html#feature-text) | Drawings | — | Manual topic | |
| [thread](../website/manual.html#feature-thread) | Model | No | `thread (choose a sourced or explicit custom profile, pitch, starts, representation and receiving Part in the Inspector; Preview and Apply)` | Requires native modeling and no pending edits. Receiving cuts need a complete matching cylinder/cone or sufficient internal wall; a new shaft does not require a sketch. |
| [transfer](../website/manual.html#feature-transfer) | Model | No | `transfer` |  |
| [tube](../website/manual.html#feature-tube) | Model | No | `tube (choose profile stock, then a sketch whose lines become members or two points, and the section placement in the Inspector; Preview and Apply)` | Requires native modeling, profile stock defined in Project → Materials and no pending edits. Members follow straight sketch lines or point pairs. |
| [undo](../website/manual.html#feature-undo) | Project | No | `undo` |  |
| use-project | Shared | Yes | `use-project NAME_OR_ID` |  |
| [vertical-cutout](../website/manual.html#feature-vertical-cutout) | Model | No | `vertical-cutout (click a wall face or choose the wall, segment and offset, set the width and through or chase depth, then Preview and Apply)` | Requires an existing wall or floor slab, native modeling and no pending edits. Choose what it cuts: the full wall height, through the wall or as a chase from one face, and/or the floor slabs under it on a range of levels (shafts, floor penetrations). Cutouts that would split the wall or cross a slab edge are refused. |
| viewport-png | Shared | No | `viewport-png` |  |
| [wall](../website/manual.html#feature-wall) | Model | No | `wall (choose a construction and route, then Preview and Apply. Use the dedicated Door and Window tools to place openings.)` | Requires native modeling and no pending edits. Wall and opening types are created with the wall or reused from the project. |
| [weld-joint](../website/manual.html#feature-weld-joint) | Model | No | `weld (attach a weld to a member connection with mark, symbol, size, process and notes)` | Requires native modeling, a member connection and no pending edits. Welds and sequences are documentation, not welding procedures or calculations. |
| [weld-list](../website/manual.html#feature-weld-list) | Model | No | `weld-list (review the suggested order and drag weld rows to reorder)` | Open the saved or suggested weld order for the current model. |
| [window-tool](../website/manual.html#feature-window-tool) | Model | No | `door / window-tool (click a wall face in the viewport or choose the wall, segment and offset, pick or define a type in the Inspector, then Preview and Apply)` | Requires an existing wall, native modeling and no pending edits. Places one opening of a reusable type at a segment offset; misfitting, top-reaching or overlapping openings are refused. Reopen an existing opening from the same tool to edit or remove it. |
| [wood-box](../website/manual.html#feature-wood-box) | Model | No | `wood-box (choose panel stock, outside dimensions and individual faces; Preview and Apply)` | Requires native modeling, panel stock defined in Project → Materials and no pending edits. Carcass panels are edited through their carcass. |
| [wood-cabinet](../website/manual.html#feature-wood-cabinet) | Model | No | `cabinet (set outside width, floor-to-top height, depth and toe clearance, then add individual shelves and choose fixed joinery or System 32 support; Preview and Apply)` | Requires native modeling, panel stock defined in Project → Materials and no pending edits. Carcass panels are edited through their carcass. |
| [wood-joint](../website/manual.html#feature-wood-joint) | Model | No | `joint (select battens or choose panel pairs in the Inspector, choose an applicable joint, then Preview and Apply)` | Requires solid rectangular battens or compatible rectangular panel pairs, native modeling, and no pending edits. |
| [wood-screw-pilot](../website/manual.html#feature-wood-screw-pilot) | Model | No | `wood-screw-pilot` | Requires current native receiving geometry and complete source-specific hardware/installation inputs; no guessed usable thread or wood point. |
