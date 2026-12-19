# Sketch lettering

In an open sketch or a 3D sketch workplane, choose **Text**, type the label and click to place it. Drag a selected label or its anchor to move it. Edits appear in the sketch while you type. Apply keeps a draft as one undoable edit. Cancel discards it. Click empty space with a clean selection to place another label.

**Size** is the height of a capital H. **Anchor** sets which of nine points of the text block sits on the placement point. **Align** positions shorter lines inside that block. Try two lines of different lengths to see the difference.

## Following a path

Choose **Follow path** and click a circle, a rectangle side or another sketch curve. For a chain of individually drawn lines, arcs or splines, use **Add edge** for each connected edge. Choose **Apply** once the preview fits. Use construction geometry if you want only the letters in your extrusion.

**Along path** measures distance in millimetres from the start in the reading direction. Circles start at the positive local X axis. **Offset** moves the baseline perpendicular to the path. **Reverse** changes the direction of travel. Rotation turns each glyph relative to its tangent. **Detach** keeps the current anchor and returns to straight text.

Letters follow the tangent at the middle of each advance. Each outline remains a rigid quadratic spline. Spline paths use an approximate distance lookup and the exact spline point and tangent. On tight curves and corners check for overlaps before extruding. Shorten text, reduce the size or adjust the start if it extends past an open end. Detach the label before deleting a referenced edge.

## Fonts and portability

Cantarell Regular and Hack Regular are always available. The picker also scans system and user font folders on macOS, Windows and Linux. It reads local TrueType outlines in TTF, TTC, OTF or OTC files up to 64 MiB with an H glyph, usable metrics and installable or editable embedding flags. Restricted, preview-only, bitmap-only, no-subsetting and cubic-only faces are skipped. Variable fonts use their default instance. The picker uses the face name. Check the font licence before sharing a design.

The project stores metrics and exact quadratic contours for the characters used, plus the face index and file fingerprint. It does not store a file path or a full font. You can reopen, move, rotate, resize, reorder and reuse saved letters without that font installed. To add missing letters, install the same font version or choose another face. There is no silent substitution.

Each label allows up to 64 characters over 16 lines using printable ASCII and ÄÖÜäöüßéèàç°±µ. The sketch has a 64-contour budget for lettering. Complex outlines, missing characters, touching contours or overlapping letters can prevent a valid profile. Inspect the region before a cut or extrusion.
