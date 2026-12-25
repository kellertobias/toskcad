# GitHub CI and desktop releases

## Repository and publication

GitHub is the primary repository at [kellertobias/TOSKCAD](https://github.com/kellertobias/TOSKCAD), as selected by the user on October 31, 2026. The release flow follows ToskLight: GitHub Actions tests and builds the application, then creates a `vVERSION` tag and hosted GitHub Release on the exact tested `main` commit. The publisher creates no release commit and leaves tracked manifests and changelogs unchanged. Forgejo mirroring is not part of this flow.

The release job alone has `contents: write` and uses the ephemeral GitHub repository token. Publication requires the repository variable `MULTICAD_RELEASES_ENABLED=true`. Unset or false keeps publication skipped while all checks and builds still run. Main/tag protection must permit this token to create release tags and assets. Tokens and signing keys never belong in source control.

## Version contract

| Commit | Release |
| --- | --- |
| `fix:` / `perf:` | Patch |
| `feat:` | Minor |
| `type!:` / `BREAKING CHANGE:` | Major |
| `docs:`, `test:`, `style:`, `refactor:`, `build:`, `ci:`, `chore:` without breaking intent | None |

Git tags are authoritative release versions. `Cargo.toml`/`Cargo.lock` retain the development workspace version; the private npm manifest has no product version and is never published. `MULTICAD_RELEASE_VERSION` and `MULTICAD_BUILD_COMMIT` stamp the built binary without changing tracked files. Archive names, embedded diagnostics and release manifests must agree with the selected version and tested SHA.

Like ToskLight, a history with no semantic tag uses a disposable `v0.0.0` analysis baseline on its root commit. It is removed before publication and never exported as a real release. The first feature selects `0.1.0`; a first patch selects `0.0.1`. A setup-only commit does not select a new version.

## Pipeline

`.github/workflows/release.yml` validates branch pushes, pull requests and manual builds. Tag pushes do not recursively trigger it.

- Metadata fetches full history and previews a release only for a main-branch push; other events use the latest reachable version or development version.
- Quality runs formatting, Clippy, actual release-engine contract tests and prototype checks.
- The reusable owned-kernel workflow tests and strictly lints the owned Rust exact-arithmetic and geometry crates on all four release targets using the dedicated coverage profile. It gates publication alongside the workspace test archive runs. Configured jobs are separate from actual hosted-run evidence.
- Tests run under [cargo-nextest](https://nexte.st), pinned in `tools/native-test-shard.mjs` and the shared CI installer. CI installs the prebuilt release through `taiki-e/install-action` on Linux and macOS. Windows verifies the SHA-256 of the official ZIP and extracts it with PowerShell. The manual regression workflow compiles the tool with `cargo install --locked`. nextest runs every test in its own process. Tests use the optimized `ci` Cargo profile (`--cargo-profile ci`) with debug assertions and overflow checks retained. Shipped executables use the normal `release` profile.
- Each crate links its integration tests into one test binary: `autotests = false` in its `Cargo.toml`, and `tests/main.rs` declares every `tests/*.rs` file as a module. A file whose helpers load further modules or crate sources stays a `[[test]]` target of its own (21 of 664 files). Each integration binary has a test that fails when a `tests/*.rs` file is declared nowhere, so a new file cannot silently drop out of the suite. The workspace builds about 40 test binaries instead of about 670; most of the saving is linking the shared crates once per crate instead of once per file. Run one file's tests with `cargo nextest run -p CRATE -E 'binary(integration) and test(/^FILE::/)'` or `cargo test -p CRATE --test integration FILE::`.
- **Compile tests** (one job per target: Linux x64, Linux ARM64, macOS ARM64, Windows x64) builds every workspace test of the exact commit once into a single nextest archive (`node tools/native-test-shard.mjs archive DIRECTORY`). The job compiles with `CARGO_TARGET_DIR` set to the workspace's `target/` rather than the configured `target/cargo`: nextest stores and extracts the target directory as `target/`, and tests start `toskcad` through its compile-time path. The same job runs the doctests, which nextest does not run, with `cargo test --doc`, plus the headless budget smoke in the `ci` profile (one run; not a performance result).
- **Test** has four runners per platform. Each extracts the platform's archive and runs one count partition of it (`node tools/native-test-shard.mjs shard ARCHIVE K`, nextest `--partition count:K/4`), which deals the tests out round-robin, so the four runners together run every workspace test exactly once. With the merged test binaries the whole archive is about 0.6 GB compressed (macOS, measured locally), smaller than one of the four per-runner archives of the former one-binary-per-file layout. The archive is extracted so its `target/` lands at the path it was built in, because tests that launch built executables use compile-time paths into it.
- **Build and package** builds, smoke-checks and archives the version-stamped executable on each platform in parallel with the tests, then produces versioned ZIPs, per-target identity records and SHA-256 checksums. Windows x64 also builds the embedded resource closure into the executable and verifies it in a directory containing only the EXE, with a separate working directory and temporary profile. With `MULTICAD_PACKAGE_TESTS=gated` the same-commit test partitions and doctests gate publication. Local packaging runs the full suite first.
- Jobs that compile restore compiled dependencies with `Swatinem/rust-cache`, keyed on the lockfile, toolchain and platform. Every job still checks out and builds the exact commit; the cache never supplies workspace crates or test results.
- `.github/workflows/native-regression.yml` keeps the named focused suites for diagnosing a failure by area. It runs only by hand (`workflow_dispatch`) and does not gate publication: every test it runs is part of the partitioned complete suite.
- Publication waits for every quality, package, test-archive and owned-kernel result and the publication activation variable. It verifies all four runtime archives' version, commit, target and checksum records, matches the standalone EXE to the executable inside the Windows ZIP, rejects missing, stale or extra files, and writes the aggregate release manifest.
- The publisher verifies the checkout and current GitHub main SHA and the expected version again before tagging. It creates no branch commit. Hosted assets include the verified runtime and source ZIPs, `toskcad-VERSION-windows-x64.exe`, their SHA-256 sidecars and the aggregate release manifest. Success and failure issue comments are disabled.

Packaging produces **native development builds**, with Parameters, constrained Sketch, initial modeling tools and native project save/recovery. Advanced workspaces and manufacturing exports remain under development; the local MCP server is included (`toskcad --mcp`); current interactive evidence is recorded in the [modeling checkpoint](verification/native-modeling-2026-10-28.md). Release jobs package the ToskCAD Rust kernel in each runtime ZIP, with a matching source ZIP containing exact application source, vendored Cargo dependencies and offline rebuild instructions. Every normal package is checked for retired geometry archives, libraries and prototype assets, embedded version/commit/target identity, Rust kernel diagnostics, runtime library imports and statically linked OpenCascade code markers. Each packaging job also runs the archived executable's self-test (every bundled example opens) and a packaged MCP workflow: `toskcad --mcp` opens a copy of the bundled drill-guide example, must report `geometry_backend: rust`, evaluates it and exports its largest part as a complete STEP file. There is one packaging mode. Aggregate verification repeats these archive checks for all four targets and requires both archives and their checksums; macOS uses ad-hoc signing without notarization. Node.js/npm are CI/developer release tools, not native runtime dependencies. The pinned release-engine/plugin versions match the inspected ToskLight lockfile.

On Windows x64, double-click `toskcad-VERSION-windows-x64.exe` to open the app. It carries the app icon, Library, examples and license notices and uses the static MSVC runtime. The executable uses the Windows GUI subsystem. Shortcuts and Open With launch the same window directly. Pass a quoted `.tcd` path to open a project. No file association is registered. For synchronous CLI use in interactive PowerShell, pipe the output to `Out-Host` (for example `& .\toskcad.exe --diagnostics | Out-Host`) and check `$LASTEXITCODE`. In interactive cmd.exe, use `start "" /wait toskcad.exe --version`. Automation clients can start the executable directly with redirected streams and wait on the process. The Windows package job checks the executable header, launches the GUI directly and via a temporary shortcut, checks opening a project path, and exercises command-line output, failure status and MCP stdio. The release manifest pairs the EXE and its checksum with the matching Windows source archive. That archive includes the material needed to build the embedded resources offline.

## Local verification without publishing

```sh
npm ci --ignore-scripts --no-audit --no-fund
npm test
npm run release:dry-run
```

The preview uses disposable local clones/bare storage; it neither changes source refs/index nor contacts GitHub/Forgejo for publication. Semantic-release may log an internal push-permission dry run against that temporary local storage; it does not push this repository. Tests exercise patch/feature/breaking/non-release histories and an already-tagged retry, plus publication/asset rejection conditions.

From a clean committed source checkout, `npm run release:package -- 0.1.0` produces the current host's native runtime and corresponding-source archives under `artifacts/release/`. It runs native tests, builds and executes that binary, and validates its version/SHA/target before archiving. The application build uses the pinned Rust toolchain, and the tests need the pinned cargo-nextest (`cargo install cargo-nextest --version 0.9.152 --locked`). macOS also requires Apple Command Line Tools for the AppKit/Foundation window adapter. Ubuntu requires `libwayland-dev` and `libxkbcommon-dev`. This is local artifact generation, not a release. Remove/move older local output versions before aggregating a complete package set; verification deliberately rejects stale extras.

Completed releases are no-ops on repeated semantic analysis. An interrupted provider upload can leave a tag/draft requiring explicit inspection and repair of that same release; do not move/delete public tags or mint a different version to conceal it. Check the actual workflow run and hosted assets before reporting a release as available. The Windows job exercises the standalone executable through its command-line and MCP interfaces. Interactive launch and workflow checks require a Windows desktop.

## Debian and Ubuntu installation

On Ubuntu 24.04+ and Debian 13+, choose `toskcad_VERSION_amd64.deb` for Intel/AMD or `toskcad_VERSION_arm64.deb` for ARM64. Check the SHA-256 sidecar, then run `sudo apt install ./toskcad_VERSION_amd64.deb` with the actual filename. The package installs the `toskcad` command, runtime resources under `/usr/lib/toskcad`, desktop entry, icon and project associations. Use apt with the next downloaded package to upgrade. ToskCAD leaves these installations under dpkg control.

The Linux packaging jobs require dpkg-dev. They derive native library dependencies from the built binary, compare the installed payload with the runtime ZIP, then install, run the headless self-test and remove the package in clean Ubuntu and Debian containers on each architecture.

## ToskCAD upgrade compatibility

Choose the `toskcad-` downloads for new installs. macOS ships `ToskCAD.app` with identifier `de.tokenet.toskcad`. Existing MCP paths keep working through the old executable name. Older updaters check the exact names inside and outside the archive. For these clients each release also includes a `multicad-` update ZIP per platform, a Windows executable and matching checksums. These carry the same build. Subsequent updates select the canonical assets and retain the user's chosen installation directory.

On the first desktop launch, ToskCAD imports the prior MultiCAD profile into its sibling ToskCAD directory without replacing existing files. The old data remains available for rollback. The import includes recents, preferences, library files, recovery copies, script workspaces and local MCP settings. An existing ToskCAD profile keeps its MCP consent choice. Caches rebuild on demand. See the [MCP guide](architecture/mcp-server.md) for client settings.

## Linux ARM64 on Raspberry Pi

Choose `toskcad-VERSION-linux-arm64.zip` on a 64-bit ARM Linux desktop. The target is built natively on GitHub’s Ubuntu 24.04 ARM64 runner. The intended Raspberry Pi baseline is Raspberry Pi OS (64-bit) Desktop based on Debian 13 (Trixie). Other ARM64 distributions need an Ubuntu 24.04-compatible glibc runtime and the system graphics libraries. Raspberry Pi OS Bookworm and 32-bit images are outside this baseline.

Extract the full ZIP into its own folder and run `./toskcad`. Keep the bundled resources beside the executable. The desktop needs a Wayland or X11 session and working graphics drivers. Native GitHub tests and package smoke checks cover the ARM64 executable and headless workflows. Interactive launch, viewport rendering and performance on a physical Raspberry Pi require separate verification.

## Desktop updates

The desktop app checks GitHub for a newer stable release after starting a stamped installation. Development builds skip the check. The offer matches the installed platform and format, including the standalone Windows executable. **Yes** verifies the published SHA-256, then restarts through the normal unsaved-work prompt. **Later** keeps the release eligible on the next launch. **Don't ask again** dismisses that version and allows a prompt for the next release.

Automatic replacement needs a writable installation location. Keep Linux and Windows ZIP installations in their own directory and save projects outside it. The updater refuses folders with extra data and keeps a rollback copy during replacement.

## Project website publication

GitHub Pages serves `website/` at https://kellertobias.github.io/TOSKCAD/. The separate `.github/workflows/pages.yml` publishes a static artifact on website changes to `main` or a manual dispatch. Its deployment job has `pages: write` and `id-token: write`; application release activation remains independent.

The [download page](https://kellertobias.github.io/TOSKCAD/releases.html) reads published releases from the public GitHub API. It matches the versioned native archive names, links their corresponding sources and checksums, and displays an empty or error state when downloads are unavailable. JavaScript is required for the live list; a direct GitHub Releases link remains available.
