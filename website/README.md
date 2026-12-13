# ToskCAD project website

`index.html`, `style.css` and `site.js` form a static project page for GitHub Pages. `releases.html` and `releases.mjs` list native downloads from GitHub Releases. There is no package installation or build step. Relative paths support the `/TOSKCAD/` project prefix.

Six bundled projects appear in alternating image-and-description sections. On smaller screens, each main image sits above its description. Clicking a project or hero image opens an in-page preview with zoom, previous/next controls and arrow-key navigation. Escape closes it and returns focus to the image link. Without JavaScript, links open the original files. Reduced motion disables the entrance and logo animations.

The palette uses `#4599D2`, sampled from the approved logo background, with pale-blue surfaces and navy text. The five named mode fields use the native colours in [`registry.rs`](../crates/multicad-ui/src/registry.rs). The copy describes the actual workbenches and references in each example; the front panel has illustrative hardware, without a KiCad import.

## Assets and evidence

The six refreshed screenshots show bundled projects opened in the native application from the [v0.19.0 release source](https://github.com/kellertobias/TOSKCAD/tree/3f93035bb429372433f2d1f89d6fe7de97fb4037). They were rendered offscreen with Metal. The gallery serves 1360 × 860 JPEGs and offers 2720 × 1720 WebPs for preview and download. The legacy apartment.jpg is from the November 9 macOS inspection build. The current Architecture capture is documented below.

| Assets | Source and capture |
| --- | --- |
| `logo.png` | Approved `assets/branding/toskcad-logo-blueprint-tosk-c.png`. |
| `icon.png` | Approved `assets/branding/app/AppIcon.png`. |
| `logo-monochrome.png` | Approved `assets/branding/toskcad-logo-titleblock.png`, used on a white footer. |
| `toolcase.jpg`, `toolcase.webp` | Motion previews the saved “Lower drawer extended” pose. |
| `toolcase-plywood.jpg`, `toolcase-plywood.webp` | Drawings shows the fitted WK-101 sheet with two evaluated plywood side views. |
| `workbench.jpg`, `workbench.webp` | Metal shows the perforated beech top, vise, welded frame and weld callouts. |
| `cabinet.jpg`, `cabinet.webp` | Motion previews the saved “Doors and drawers open” pose. |
| `front-panel.jpg`, `front-panel.webp` | Metal shows the aluminium housing, illustrative controls and printed ends. |
| `drill-guide.jpg`, `drill-guide.webp` | Common shows the 13-part guide with its bushings and knobs. |
| `drill-guide-print.jpg` | November 1 Print preview shows the four tagged printed parts and excludes the hardware. |
| `workbench-vise.jpg` | November 1 vise detail in Common. |
| `apartment.jpg` | Refreshed apartment in Architecture with its linked bench and cabinet, using a 1.2 m display section to show the furniture. The cut is uncapped and leaves source geometry unchanged. |

The November 1 print preview and vise detail use the native executable from the successful [macOS package job](https://github.com/kellertobias/TOSKCAD/actions/runs/41280782003/job/124772142089) at source commit `0562e39bf798694ab678d0baa950d01c66370994`. The capture copy has a separate bundle identifier and a new ad-hoc signature so input stays separate from other running ToskCAD windows. Its executable SHA-256 is `05cceb75cb46ec4a2cefaee4908c98e7878e00b30cf6d0130b827a20aad9c1f7`. Application code and bundled project files are unchanged. This locally signed capture copy is not a distributed release artifact.

The legacy capture copies use cameras saved through the native MCP API. The bundled project files are [`toolcase.tcd`](../examples/toolcase.tcd), [`examples/welded-workbench.tcd`](../examples/welded-workbench.tcd), [`cabinet.tcd`](../examples/cabinet.tcd), [`front-panel.tcd`](../examples/front-panel.tcd), [`drill-guide.tcd`](../examples/drill-guide.tcd) and [`apartment.tcd`](../examples/apartment.tcd). The apartment's references were explicitly refreshed while retaining its project, room and placement identities. Its sofa and coffee table leave the bedroom approach clear.

The print package preserves model coordinates, including the guide fence below Z=0. The slicer must orient and arrange the parts. Export verification does not establish printability or a fit for every printer.

The SVG sheets are evaluated native drawing exports:

- `workbench-weld-plan.svg`: canonical portrait sheet with 22 numbered weld callouts and a compact weld schedule.
- `workbench-assembly-plan.svg`, `workbench-top-plan.svg`, `workbench-frame-cut-list.svg`: WB-101, WB-103 and WB-104, including the drilled top, machining schedule, member cuts and BOM. The top is a drawing sheet, not a CNC contour file.
- `cabinet-connector-plan.svg`: panel views with shelf-pin rows, hinge cups and runner screw positions.
- `cabinet-cut-list.svg`, `cabinet-assembly-plan.svg`: C-107 panel cutting list and C-101 assembly views.
- `drill-guide-plan.svg`: top and front views with associative overall dimensions.
- `apartment-plan.svg`: floor plan with wall cuts, door swings and evaluated dimensions. It is generated from the model, rather than authored as a separate constrained sketch.

Regenerate a sheet with `cargo run -p multicad-app --example website_plan --locked -- examples/welded-workbench.tcd WB-102 website/assets/workbench-weld-plan.svg`. The command accepts any page number in the project, including cabinet pages `C-101`, `C-103` and `C-107`, drill-guide page `DG-101` and apartment page `AP-101`. The exporter refuses unresolved views or detached dimensions and leaves the input unchanged.

The workbench and cabinet schedules are shown in the drawing sheets above. The weld plan includes 22 numbered welds in the authored sequence. Keep these examples visual; CSV files are not published on the website.

WB-103 also carries explicit grid callouts from the evaluated `list_parameters` output in `workbench-parameters.json`: 20 mm through holes, 80 mm pitch and 390/140 mm edge offsets. After regenerating the native sheet, run `node tools/website-bench-plan.mjs website/assets/workbench-top-plan.svg website/assets/workbench-parameters.json website/assets/workbench-top-plan.svg`. It adds readable parameter values in the sheet's unused area without changing the exported geometry.

The front-panel drawing uses a different route because this release has no flat-pattern producer in Drawings. `front-panel-flat-pattern.json` is the native `unfold_sheet` result for the actual sheet Part in `examples/front-panel.tcd`; `front-panel-developed.dxf` comes from `export_sheet_dxf` for that same Part. `front-panel-flat-plan.svg` presents those developed contours on a dimensioned sheet. It is a website drawing of native geometry, not a screenshot or evidence of an implemented flat-pattern drawing tool. It preserves the display opening, fourteen circular holes and two bend lines. Bend IDs follow model feature order, not a press-brake sequence.

Regenerate that presentation with `node tools/website-flat-plan.mjs website/assets/front-panel-flat-pattern.json website/assets/front-panel-flat-plan.svg`. The developer-only renderer accepts closed straight contours and full circles, and rejects unsupported or inconsistent input. `node --test tools/website-flat-plan.test.mjs` checks the actual blank against independent bend-allowance and area calculations, and checks failure cases. No Node.js runtime is added to the application.

Website drawing sheets use the Blueprint palette: white ink on #143e70 paper. After regenerating a sheet and its parameter callouts, run `node tools/website-blueprint.mjs PATH.svg`. This adds an idempotent SVG presentation block; the model geometry, annotations, line weights and embedded logo source stay intact. Sheets open in the preview. Most also offer Save. `node --test tools/website-blueprint.test.mjs` checks the published example sheets and rejects invalid paper extents.

All imagery belongs to this project. No stock images, synthetic application screenshots or substituted geometry are used. Keep captions and provenance current when replacing captures.

## Preview and verification

Serve `website/` with a local static HTTP server. The copy received a humanizer pass, and the page was reviewed at desktop, tablet and phone widths. Evidence lives in ignored `.taste-skill/redesign/`. The skill's official probe and judges run through passive local preview instrumentation; browser interactions and screenshots use CUA. That instrumentation is not published.

## Deployment and downloads

The [Pages workflow](../.github/workflows/pages.yml) uploads only `website/` and deploys through the GitHub Pages environment. The repository Pages build type is GitHub Actions. Deployment is independent of the GitHub-native application release gates. CSS and script URLs carry a revision query to refresh cached assets and behaviour.

The downloads page fetches the public releases API for `kellertobias/TOSKCAD`, showing up to six published semantic releases with platform binaries, sources and SHA-256 links. It accepts asset URLs only from that repository and release. A platform download appears when its runtime ZIP, source ZIP and checksum are present. Missing releases, API failures and timeouts leave the direct GitHub Releases link available; failures also offer Retry. No token is needed or included.

Run `node --test tools/website-releases.test.mjs` to check release filtering and asset selection. The same checks run with `npm test`.

### Tool-state captures

The homepage and manual use native ToskCAD 0.22.0 captures of the Cabinet Assistant, weld W1, folded front-panel stock and bend properties, a trial XY sketch on a copy of the drill-guide example, the arranged drill-guide print plate, the apartment's active drawing sheet and the Toolcase's saved Lower drawer extended pose. The gallery insets magnify real ribbon controls for each featured workflow. The front panel uses the app’s native four-view layout. The drill-guide sketch places three 12.2 mm circles over the actual bushing seats. The traffic lights are part of the WebP captures, placed before the native app title. The hero uses the editable workshop assembly from the video with the gearbox placement editor open. The Tube / profile image captures the live editor in the welded workbench project.

The landscape WB-102 presentation keeps the native isometric and its 22 weld callouts at drawing scale on the left. The unchanged order table is on the right, with the original title block below. The viewport paper in the apartment capture reflects the running app. The plan next to it opens as a blueprint.

## Feature manual

The manual preserves each feature’s bookmark and makes the full text available without JavaScript. The enhanced view lets readers choose a category, filter its tool list, and open one tool at a time. It reuses reviewed ribbon artwork where available and uses workspace symbols for entries without dedicated artwork. Every manual entry has its own native screenshot. The [recipe list](../tools/manual-recipes.json) maps each feature ID to a workspace, project fixture, ordered actions, expected visible text and applicable geometry checks. [Image hashes](../tools/manual-screenshots.json) bind that list to the checked-in WebPs.

Run `python3 tools/manual-screenshots.py` from the repository root with Pillow, Node, the pinned Rust toolchain and a working GPU. The reference captures use macOS and Metal. Add `--website` to refresh the native apartment and Move Face examples and recompose the website set from those captures and the saved inputs below. Review the resulting images and commit them with the updated manual and hashes. The command uses an isolated Cargo target and a temporary capture folder. It opens no desktop windows and never moves the system pointer.

The runner sends events to the production UI at 1360 × 860 logical pixels and renders at 2× density. Modeling previews use the native backend. A command that opens an external dialog or writes files is shown at button press, before release. MCP shows the disconnected control and local history without opening a socket. The import examples use the repository's STEP and KiCad test files. The compositor only adds the window frame to manual images. It preserves the full tool and viewport.

For a new entry, add a recipe at the same position as its article. Use `invoke:` with a registry ID, `click:` or `press:` with a painted label, and `field:` followed by `type:` for numeric edits. Include specific Inspector text. Add `@model:` and the tool name for a modeling form, `@selection` for selected bodies and `@preview` for an applicable result. Model bounds are in millimetres. Standalone tools check their preview bounds and equipment checks the newly placed occurrence. Other models check the underlying fixture. A failed recipe stops publication. The app can generate new internal IDs when it opens a fixture, so compare the validated state and framing when reviewing regenerated files. Run `node --test tools/website-manual.test.mjs` to check coverage, links, resolution and image identity without a GPU.

The command panels show current in-app tokens and arguments. ToskCAD 0.22.0 opens the Inspector for `box`. It rejects extra arguments to `box` and reports `model.box` as unknown. Follow [CAD-688](https://plans.tokenet.de/CAD/688) for argument-driven modeling tools.

The workshop image enlarges the viewport. The apartment uses the native camera to frame the model, keeping the complete Levels sidebar, Elevation overlay and origin marker in view. The drill-guide sketch uses `rect 4 4 116 86` on a copy of the bundled project with the three working bushing circles visible.

### Screenshot composition

The direct face example requires a build containing CAD-687. Publish that example with the corresponding release. To capture it without a desktop window, run `node tools/with-temporary-cargo-target.mjs cargo run --locked -p multicad-ui --example project_shell_review -- Move-face.tcd /tmp/toskcad-move --move-face`. This mode creates Box 1 in memory, selects its top face and enters 10 mm in the Z field. Run `python3 tools/website-screenshots.py /tmp/toskcad-move --move-face` to generate both WebPs. The manual’s Extrude example uses its separate Join preview.

To update the Architecture image, run `node tools/with-temporary-cargo-target.mjs cargo run --locked -p multicad-ui --example project_shell_review -- examples/apartment.tcd /tmp/toskcad-apartment --website-apartment` on a machine with a GPU. Check the floor name and elevation at the origin and the slab thickness in the side overlay. Copy `/tmp/toskcad-apartment/apartment-1360x860-2x.png` to `tools/fixtures/website-screenshots/apartment.png` before rebuilding the WebP. This mode renders the real application offscreen and removes the pointer.

Run `python3 tools/website-screenshots.py` with Pillow installed to rebuild the five published images from the native inputs in `tools/fixtures/website-screenshots/`. Pass a capture directory to regenerate from a fresh set. The compositor accepts 2720 × 1720 native captures named `workshop.png`, `apartment.png`, `drill-guide.png`, `cylinder.png` and `sketch-select.png`. Use the workshop Move / Copy Inspector, the apartment Architecture viewport, the drill-guide XY sketch, a ready Cylinder preview, and Sketch Select with a circle selected. Use `--output` to check a candidate set without writing into the site. This script reproduces the composition and WebP encoding from those five inputs.
