# Capture the native application

Use a **trusted** timeline and project in an isolated output location. These commands drive real application controls, including exports. Review the inputs before running them. The offscreen window has its own pointer and keyboard focus. It requires a working GPU adapter. On macOS, the still capture renderer draws the three window buttons in the space reserved for AppKit. Film frames omit operating system window decorations.

Run the published executable from the matching repository checkout. Record its version, Git commit, release archive checksum and executable checksum before starting. Use the same executable for the stills and the film. The output directory must be new and its parent must exist.

## Website stills

```sh
"$TOSKCAD" --capture tools/manual-recipes.json /tmp/website-review
```

Each recipe specifies a workspace, fixture, actions, expected visible labels and optional model bounds. The native renderer saves a cursor-free 2720 × 1720 PNG and a JSON receipt with a SHA-256 checksum. A failed batch may contain diagnostic receipts. Publish only a complete batch with a successful exit status. Run the website tools from the repository root so they can load the examples and test fixtures.

## Film takes

Use an input timeline for film. The example below opens a blank project and edits its name through the keyboard.

```json
{
  "mode": "Project",
  "steps": ["field:Project Name", "type:Workshop", "key:Enter", "revision:1", "wait:15"],
  "snapshot": true,
  "stream": true
}
```

Save it as `take.json` and run the following in a shell with pipeline failure detection.

```sh
set -o pipefail
"$TOSKCAD" --record take.json /tmp/workshop-take |
  ffmpeg -n -f rawvideo -pix_fmt rgba -s 1920x1080 -r 30 -i pipe:0 \
    -an -c:v libx264 -crf 14 -pix_fmt yuv420p workshop-take.mp4
```

- Set `stream` to false for a rehearsal without FFmpeg. Each run produces `last.png` and an `events.jsonl` trace with frame numbers, visible text and document revisions. Check the final frame and application status before using the footage.
- With `snapshot` enabled, use the saved `result.tcd` as the next timeline's `project`. Paths are relative to the working directory. Reopening resets the session revision.
- Use `click`, `extend-label`, `hover-label` and `field` with visible control names. Use `type` to replace the current text, `write` to append and `key` for keys such as Enter.
- Use `at`, `hover`, `extend` and `drag` with comma-separated logical coordinates in the 1360 × 765 window. Use `world`, `hover-world` and `extend-world` to project model coordinates to the current camera before sending pointer input. The pointer and click halo are drawn in the film.
- Use `ready` with visible text, `revision` with a session revision and `scene:ready` for native rebuilds. `wait` takes a frame count. Check frame counts again after a new capture since rebuilds are asynchronous.

In Render, click Save PNG and use `png:saved` to wait for the full-resolution image in `render.png`. The final UI frame and the exported image are separate files.

The recording file picker directs a 3MF save to `part.3mf` inside the take directory. Validate the package separately. A successful replay alone does not establish that the result is printable.
