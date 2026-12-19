# Shipped demo projects

Demo projects are ordinary native `.tcd` files that a person can open, edit and save. They are not test fixtures written by hand.

## Location and generation

- **Files:** `examples/` at the repository root, one `.tcd` per demo, listed in `examples/examples.json`. The directory is outside every crate and ships as application data (see [Bundling and the Examples gallery](#bundling-and-the-examples-gallery-cad-186)).
- **Generators:** each demo has a generator in `crates/multicad-app/examples/`. It builds the project through the typed transaction API that the window and the MCP server share. The native kernel compiles every geometry transaction before it commits.
- **File information:** the generator sets the document name, a description and a preview image through `project_file::info::edits` (see [file metadata](file-metadata-library.md)). It saves the file through the production `ProjectStore`. Capture on save stays on, so a user's own save replaces the preview with their 3D view.
- **Regeneration:** a generator refuses to overwrite a file. To refresh a demo, delete the file and run the generator again. Entity identities are new on every run, so the bytes change even when the design does not.
- **Drift check:** each demo's app test opens the shipped file and also builds the project fresh, then compares names, geometry records, schedules and file information. A generator change without a regenerated file fails that test.

## Bundling and the Examples gallery (CAD-186)

Source: [`examples.rs`](../../crates/multicad-ui/src/examples.rs) (catalog, location, copies), [`examples_gallery.rs`](../../crates/multicad-ui/src/application/examples_gallery.rs) (gallery, welcome cards, open-as-copy), [`bundled_examples.rs`](../../crates/multicad-app/src/bundled_examples.rs) (production wiring, self-test) and [`native-package.mjs`](../../tools/native-package.mjs) (packaging).

### Manifest

`examples/examples.json` lists the gallery in display order. Each entry names a top-level `.tcd` and, optionally, the other files in `examples/` it needs (relative paths, `/` separators, no `..`):

```json
{
  "format": "toskcad.examples",
  "version": 1,
  "examples": [
    { "file": "welded-workbench.tcd" },
    { "file": "house.tcd", "requires": ["cabinet.tcd", "welded-workbench.tcd"] }
  ]
}
```

The catalog order follows examples.json. The short excerpt above omits the other furniture. A new demo must be added here. Packaging refuses an unlisted `.tcd`. At run time an unlisted top-level `.tcd` is still shown after the listed ones, sorted by name.

### Package layout and validation

| Platform | Location |
|---|---|
| macOS | `MultiCAD.app/Contents/Resources/examples/` (sealed by the bundle signature) |
| Windows, Linux archives | `resources/examples/` beside the executable |
| Debug builds from the repository | `examples/` in the checkout; release builds never embed this path |

`assembleRuntime` (used by `./build` and release packaging) copies exactly the manifest, the listed demos and their `requires`. Before copying it refuses, with the file name and a fix: a missing manifest or listed file, an unlisted `.tcd`, a missing or unsafe `requires` path, a container whose signature, version, manifest checksum, source checksum or length is wrong, trailing data, a recovery snapshot, and an absolute developer path (`/Users/…`, `/home/…`, `C:\Users\…`, `/private/var/folders/…`) in the manifest or source. The packaged smoke run (`multicad --self-test`) then finds the examples beside the packaged executable and opens every one with the production `ProjectStore`; it fails when none are found.

### Gallery and welcome screen

- **Examples** is in the File menu, in the tool finder (`examples`, `example`, `demo`, `sample`, `gallery`) and on the welcome screen. It opens a window of example cards.
- The welcome screen shows the same cards under "Start from an example" when the recent-project history has loaded and is empty. With recent files it shows them as before; Examples stays one click away.
- Each card shows the file's own name, description (three rows; the full text on hover) and saved preview, read with `project_file::card` like recent-project cards. A missing or unreadable example keeps its card with the reason and "Reinstall ToskCAD to restore its bundled examples"; it cannot be opened. A missing examples folder lists the folders searched.

### Editable copies

Selecting a card copies the example, then opens the copy through the ordinary open path:

- **Folder:** `<Documents>/ToskCAD Examples/` — `~/Documents` on macOS, `%USERPROFILE%\Documents` on Windows (a OneDrive-redirected Documents folder is not detected), `$XDG_DOCUMENTS_DIR` or `~/Documents` on Linux, falling back to the home folder, and to the application-data folder when no home folder is known. The folder is user data: app upgrades and reinstalls never touch it.
- **Dependencies:** every bundled file the example needs (its `requires`, followed transitively, plus whatever the dependency hook returns) is copied to the same relative path, so sibling references resolve. A dependency that already exists is kept as the user left it.
- **The example itself:** written as `<file>.tcd`. If that file exists unchanged, it is reused. If the user changed it, it is kept and a new copy `<stem> 2.tcd` (3, 4, …) is written. Files are written to a temporary name and renamed, and copies are made writable.
- **Origin:** the status line reads "Opened your editable copy of the example “…” · path · the bundled original stays unchanged". The tab shows the copy's file name.
- **Protection:** Save, Save As and the replace confirmation refuse any destination inside the bundled examples folder, including new names. Opening a bundled original with Open, a recent entry or the operating system opens a copy instead.
- **Hook for cross-file references:** `ExampleLibrary::resolver` (`examples::DependencyResolver`) receives a bundled `.tcd` path and returns the bundled files it references. `bundled_examples::library()` and the self-test install `project_references::referenced_files`, which returns the stored paths of the file's [project references](project-references.md). The house copy therefore gets `cabinet.tcd` (with the cabinet's own `libraries/cabinet-hardware-library.tcd`) and `welded-workbench.tcd` beside it, where its references find their sources again. The manifest's `requires` lists the same files so packaging copies them.

### Limitations

- Native interactive macOS evidence (first launch with no recents, Examples with recents, edit/save/reopen of each demo) is pending human review. Automated evidence: headless egui tests of the welcome screen and gallery, open-as-copy and original protection; catalog, copy and location unit tests; package layout and validation tests; the packaged self-test.
- Windows and Linux layouts are covered by the packaging code and its tests on macOS only until CI runs them.
- `multicad --mcp --project` does not refuse a bundled original; an MCP client could write one if the operating system allows it (a signed macOS bundle then fails its signature check).
- The cabinet (CAD-182) is listed first and requires `libraries/cabinet-hardware-library.tcd`, the pinned hardware symbols' source library. The library sits in a subfolder so it is copied with the cabinet but not shown as a demo of its own.

## Toolcase (CAD-291)

Generate the editable case and its fabrication outputs from the repository root.

```sh
cargo run -p multicad-app --example werkzeugkoffer_2 --locked -- examples/toolcase.tcd artifacts/tool-case-exports
```

Open the example and use **Project → Parameters** to change `drawer_disk_cell`, `small_runner_play` or `dovetail_fit`. Use **Motion** for the closed and extended poses and three saved clearance studies. **Drawings** shows the mirrored side countersinks. **Project → Export** contains the six through-cut profiles, fabrication paperwork and print layouts.

The 185 mm large-drawer travel is a design assumption pending measurement of the installed slides. The slide models include their envelopes and hole patterns. The aluminium side frames represent the finished shape, with the notch locations recorded in the drawing and the separate aluminium cut list. Check stock and fastener fit before fabrication.

## Welded steel workbench (CAD-183)

`examples/welded-workbench.tcd`, generated by

```sh
cargo run -p multicad-app --example workbench_demo --locked --offline -- examples/welded-workbench.tcd
```

### Design choices

| Item | Choice |
|---|---|
| Worktop | 1500 × 1000 mm, 40 mm solid beech (`Beech block 40`, grain along the length), resting on the frame top |
| Height | Frame top 860 mm, working surface 900 mm |
| Tube | RHS 60×40×3 S235, the 60 mm side vertical on rails and along the rails on legs; 6000 mm bars |
| Top frame | Four rails with mitered corners, 50 mm inside the worktop edge on all sides |
| Legs | Four legs, 40 mm in from the frame corners, butted under the front and back rails, standing on 80×80×8 flat bar foot plates |
| Stretchers | Two side stretchers 150 mm above the floor, butted between the legs, and a long stretcher at mid depth butted between them |
| Top attachment | Four 40×5 flat bar tabs, 50 mm long, butted to the inside of the front and back rails, flush with the frame top; four Ø4 × 25 mm pilot holes in the worktop underside over the tab centers, for wood screws from below |
| Welds | 22 connections, each with one 3 mm fillet weld (135 MAG) in the sequence "Workbench frame sequence": top corners, leg tops, foot plates, side stretchers, long stretcher, tabs. Tabs get a 40 mm weld across the tab end; all others are all around |
| Hole grid | 10 rows × 10 columns, Ø20 through, 80 mm pitch, centered on the top (edge offsets 390 mm and 140 mm) |

### Parameters

| Parameter | Default | Drives |
|---|---|---|
| `top_length`, `top_depth` | 1500, 1000 | Worktop, frame, stretchers, tabs, the centered grid |
| `top_overhang` | 50 | Worktop edge to the frame outside |
| `frame_height` | 860 | Frame top and worktop underside |
| `stretcher_height` | 150 | Stretcher centerlines |
| `hole_diameter` | 20 | Grid hole diameter |
| `hole_pitch` | 80 | Grid pitch in both directions |
| `hole_edge_x`, `hole_edge_y` | `=($top_length - 9 * $hole_pitch) / 2`, `=($top_depth - 9 * $hole_pitch) / 2` | Worktop edges to the first column and row. Replace the expression with a number to move the grid off center |

The grid is one drill operation with 100 parameter-bound hole centers. A grid that would leave the worktop face is refused before commit. The hole count is fixed at 10 × 10.

### Drawings, schedules and exports

The drawing book has four A3 pages at 1:10:

- **WB-101** assembly: front, side and top views with associative overall dimensions;
- **WB-102** weld plan: an isometric frame view with weld symbols and the weld sequence table;
- **WB-103** worktop drilling: the worktop plan, the machining schedule and the panel cut list;
- **WB-104** the member cut list and the BOM.

Tables come from `multicad_model::schedules`. After a parameter edit they are stale page content until they are placed again; the generator's `refresh_tables` does that. The export sets are "Workbench frame and drawings" (PDF, STEP) and "Worktop drilling" (1:1 DXF of the upper face, STEP).

### Fabrication assumptions not modeled

- No load rating, weld strength, welding procedure, distortion allowance or fabrication approval is implied.
- The clearance holes in the tabs and the screws are not modeled: weldment members cannot yet be machined, and screws would be purchased Parts. The tab holes are drilled on assembly to match the pilot holes.
- Tube ends are open; no end caps, leveling feet or floor anchors.
- Holes closer than their diameter are not refused; choose `hole_pitch` larger than `hole_diameter`.
- Grid holes near the frame may run over a rail; the default grid clears the rails by 40 mm.

### Reuse in other demos

The whole file is the reusable unit. Another project places it as a pinned [project reference](project-references.md): its 20 Parts become one static symbol definition, with the relative path, document identity and source hash of `welded-workbench.tcd`. Linden House and Workshop uses this in its workshop.

### Preview

The preview is rendered without a GPU by the generator: an orthographic isometric view of the native solids' tessellation, flat-shaded in the material colors, then downscaled and encoded by `preview_capture::preview_from`.

## Linden House and Workshop (CAD-743, CAD-745, CAD-746, CAD-760)

Open **Examples → Linden House and Workshop**. In **Project → Related examples** select a piece of furniture to open its editable copy. From that project, follow **Linden House and Workshop** back to the house. The reverse link comes from the catalog. Only the house stores references to the furniture. Save any changes to a piece and refresh its reference in the house.

| Location | Placed projects in the Examples folder |
| --- | --- |
| Basement | Existing welded-workbench and cabinet with its hardware library, plus pantry-shelves |
| Ground floor | kitchen-base, dining-table, reading-table, sofa, window-seat |
| Upper floor | bed, wardrobe, vanity, mirror, linen-cabinet, towel-rail |

Each listed name is a separate .tcd file. The 12 new furniture examples contain grouped solids editable in Model. Appliances, sinks, sanitary fixtures and lights retain their equipment families and hosts. Taps, bath mat and trim stay local. The old apartment remains a regression fixture under examples/legacy and is excluded from packages.

The house keeps pinned geometry even when opened without its sources. In **Model**, expand a floor to show its structure, windows and furnishings. The street runs along the south side. A side ramp and six risers provide two routes to the landing.

| Datum | Elevation in mm |
| --- | ---: |
| Basement floor | −2,000 |
| Street | 0 |
| Top of basement wall | +700 |
| Entrance floor | +1,000 |
| Upper floor | +4,000 |
| Wall head | +6,700 |
| Attic floor | +7,000 |

Each perimeter defines its own 300 mm floor slab. The two half-turn stairs cut openings in the floors above. A ladder leads through an 800 × 1,400 mm opening to the storage attic. Expand **Hipped roof** and hide **Metal covering** and **Decking** to see the spruce rafters and ridge purlin. The 30° roof has a 26 mm deck and 0.8 mm steel covering, measured vertically. The raised seams and caps show the outer profiles of folded metal. They are simplified solids and overstate metal mass.

In **Model → Architecture**, drag **Cut height** down the right side of the 3D viewport. The section cuts through the whole site, including the basement. Use **Reverse visible side** in the section menu to look up from below. Click the height readout to restore the full view. The 2D plan keeps its own cut.

Try `cutaway use Living rooms` in the command line. The other saved planes are `Cellar plan`, `Bath and bedrooms`, `Attic framing`, `Cross section` and `Stair section`. Use `cutaway off` to restore the exterior.

In **Render**, switch from **Street** to **Garden**, **Bathroom** or **Attic**. The bathroom uses level-hosted fixtures and a ceiling light. Window trim and taps are editable solids placed for this layout. If you move an opening, move its trim too.

**Drawings** contains seven A3 sheets. A-01 shows the site and roof at 1:125. A-02 through A-04 show the three floor plans at 1:50. A-05 cuts through the stair flights and A-06 faces the entrance. A-07 cuts the roof at +7,800 mm to show the attic. The floor dimensions reference wall faces. Room names and elevation labels are drawing notes. This is a concept study. Building regulations, accessibility and structural performance have not been assessed.

### Inspect the canopy screws

Open **Simulation → Forces → Connections**. The saved **Entrance canopy** study isolates the blue fixed header above the door. Click a numbered marker to inspect that connection, even when the panel covers the screw. Orbit below the panels to see the screw heads. Each connection links the header to a numbered plate. Its marker is a separate occurrence of the DIN 571 6 × 60 mm library screw.

| Panel from left when facing the door | Force Z (N) | Force Y (N) |
| --- | ---: | ---: |
| 1 | −90 | −25 |
| 2 | −120 | −25 |
| 3 | −165 | −25 |
| 4 | −240 | −25 |

In **Adjust forces**, find **Canopy panel 4** and change **Force Z** to −480 N. Return to **Connections**. Only screw 4 crosses the example's comparison threshold. Reset the load to −240 N to restore the saved case.

These are assumed net loads at each panel center. Gravity is off. Each steel panel, arm and plate (7,850 kg/m³, reference modulus 200,000 MPa) carries its own load to the concrete header (2,400 kg/m³). There is no load sharing. The header is fixed independently of the masonry. Each screw passes through a 14 mm plate into an assumed DuoPower 8 × 40 plug in dry C20/25. The model omits drilled holes and sleeves.

The load center lies 614 mm outward and 113 mm above the fixing. The check adds direct outward force to the opening moment divided by an assumed 180 mm contact arm, then combines that tension with vertical shear as a vector. The resulting color compares demand with the catalog's single-plug value. This illustration does not check screw bending, anchor interaction, the attachment of the header, or structural safety.

### Rebuild the house

Use `--reuse-furniture` as the last argument to retain existing furniture identities when only the house changes. In that case copy just the house file back.

To rebuild, choose a new output directory. Run from the repository root with the shipped workbench, cabinet and house cover available. Copy the generated house and all twelve furniture files together into examples/ after verification. The generator reopens the file and exports the drawing book there. For a catalog preview, export the Street camera as a PNG and pass that path as the second argument on a second run in a new directory.

```sh
cargo run --locked -p multicad-app --example house_demo -- artifacts/house
cargo run --locked -p multicad-app --example house_demo -- artifacts/house-with-cover artifacts/house/street.png
```
