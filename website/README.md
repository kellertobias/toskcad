# ToskCAD project website

`index.html`, `style.css` and `site.js` form a static project page for GitHub Pages. `releases.html` and `releases.mjs` list native downloads from GitHub Releases. There is no package installation or build step. Relative paths support the `/TOSKCAD/` project prefix.

Six bundled projects appear in alternating image-and-description sections. On smaller screens, each main image sits above its description. Clicking a project or hero image opens an in-page preview with zoom, previous/next controls and arrow-key navigation. Escape closes it and returns focus to the image link. Without JavaScript, links open the original files. Reduced motion disables the entrance and logo animations.

The palette uses `#4599D2`, sampled from the approved logo background, with pale-blue surfaces and navy text. The five named mode fields use the native colours in [`registry.rs`](../crates/multicad-ui/src/registry.rs). The copy describes the actual workbenches and references in each example; the front panel has illustrative hardware, without a KiCad import.

## Assets and evidence

The current screenshot and film sources are listed in [the capture record](../tools/website-capture.json). The [homepage recipes](../tools/website-recipes.json) specify the editable logo drawing, bundled examples, Move demonstrations, viewport modes, drawings, render and simulation studies. The [homepage image index](../tools/website-screenshots.json) records the source PNG and UI receipt checksums as well as the published WebP hashes. The four Move thumbnails crop only the viewport. Open any thumbnail to inspect the whole application window.

The approved logo, icon and monochrome logo come from `assets/branding`. Older gallery images kept for historical links are excluded from the capture pipeline.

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

Run `node --test tools/website-releases.test.mjs` to check release filtering, asset selection and local publication times. Both the latest and archived releases display the visitor’s UTC offset at publication and retain the original timestamp in the HTML. The same checks run with `npm test`.

### Tool-state captures

Download the macOS package for the intended release and verify its checksum. From a matching checkout, run the following with a working GPU, Pillow, Python and Node. Set `TOSKCAD` to the path of the published executable inside the app bundle. The commands require fresh output directories.

```sh
python3 tools/manual-screenshots.py --binary "$TOSKCAD" --captures /tmp/toskcad-manual
python3 tools/website-screenshots.py --binary "$TOSKCAD" --captures /tmp/toskcad-home
python3 tools/website-screenshots.py --verify --captures /tmp/toskcad-home
node --test tools/website-manual.test.mjs tools/website-capture.test.mjs
```

The [offscreen runner](../docs/native-captures.md) sends input to the native application. The stills show the application at 2× density without a cursor. On macOS, the native still renderer draws the three window buttons at their usual positions in the reserved header space before hashing the PNG. The four Move detail crops omit the header. Review the images before committing the WebPs, the two image indexes, the versioned links and the capture record. Keep the original PNGs and JSON receipts outside the deployed site. Record the homepage executable and index checksum under `homepage` in the capture record. The `manual` and `film` entries record their own source releases. Update only the entries you regenerate. The film uses `--record`, separate trusted input timelines and visible pointer feedback.

The landscape WB-102 presentation keeps the native isometric and its 22 weld callouts at drawing scale on the left. The unchanged order table is on the right, with the original title block below. The viewport paper in the apartment capture reflects the running app. The plan next to it opens as a blueprint.

### Finished render

Open the [saved drill guide](assets/drill-guide-studio.tcd) in Render. The scene keeps a 40° perspective camera, sun and point light. The project includes PETG parts and steel hardware. Save PNG exports the full image without UI overlays.

To reproduce the published image, run the matching release from the repository root with a fresh output directory.

```sh
"$TOSKCAD" --record tools/fixtures/website-screenshots/export-render.json /tmp/guide-export
cmp /tmp/guide-export/render.png website/assets/drill-guide-render.png
```

The [preparation timeline](../tools/fixtures/website-screenshots/prepare-render.json) starts from the bundled drill guide and saves the camera. To rebuild the scene, run it with `--record`, copy its `result.tcd` to `website/assets/drill-guide-studio.tcd`, then repeat the export. Copy `render.png` unchanged into the site and refresh its provenance and link hashes. The logo download is a byte-for-byte copy of `assets/branding/toskcad-logo.tcd`.

## Feature manual

The manual preserves each feature’s bookmark and makes the full text available without JavaScript. The enhanced view lets readers choose a category, filter its tool list, and open one tool at a time. It reuses reviewed ribbon artwork where available and uses workspace symbols for entries without dedicated artwork. Every manual entry has its own native screenshot. The [recipe list](../tools/manual-recipes.json) maps each feature ID to a workspace, project fixture, ordered actions, expected visible text and applicable geometry checks. [Image hashes](../tools/manual-screenshots.json) bind that list to the checked-in WebPs.

For a local rehearsal, run `python3 tools/manual-screenshots.py` in a disposable checkout. This builds an example in a temporary Cargo target and replaces the checkout's manual images. For release evidence, always pass the published executable. Both modes use the native modeling backend. Actions that open an external dialog or write files can stop at button press. The MCP example shows disconnected controls without opening a socket. Import examples use the repository's STEP and KiCad test files.

For a new entry, add a recipe at the same position as its article. Use `invoke:` with a registry ID, `click:` or `press:` with a painted label, and `field:` followed by `type:` for numeric edits. Include specific Inspector text. Add `@model:` and the tool name for a modeling form, `@selection` for selected bodies and `@preview` for an applicable result. Model bounds are in millimetres. Standalone tools check their preview bounds and equipment checks the newly placed occurrence. Other models check the underlying fixture. A failed recipe stops publication. The app can generate new internal IDs when it opens a fixture, so compare the validated state and framing when reviewing regenerated files. Run `node --test tools/website-manual.test.mjs tools/website-capture.test.mjs` to check coverage, links, resolution and image identity without a GPU.

The command panels show in-app tokens and arguments. Run `commands` to search the registry and `help box` to check a signature. Regenerate the [command inventory](../docs/command-coverage.md) after changing the registry.

The workshop and apartment use native camera framing. The apartment shows the Levels sidebar, elevation overlay and origin marker. The drill-guide sketch uses `rect 4 4 116 86` on a copy of the bundled project with the three working bushing circles visible.
