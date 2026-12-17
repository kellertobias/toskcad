#!/usr/bin/env python3
"""Regenerate the homepage from the native release's offscreen captures.

Run with --binary PATH to capture and publish, or --captures DIR to reuse a
complete native batch. Combining them retains the raw captures in a new DIR.
--verify checks the published files without running the app. Add --captures
DIR to also verify their original PNGs and native UI evidence.
"""
import argparse
import platform
from hashlib import sha256
import json
from pathlib import Path
import re
import shutil
import subprocess
from check_window_controls import check_window_controls
from tempfile import TemporaryDirectory

TOOLS = Path(__file__).resolve().parent
ROOT = TOOLS.parent
SITE = ROOT / "website"
MANIFEST = TOOLS / "website-recipes.json"
INDEX = TOOLS / "website-screenshots.json"
DETAILS = {"move-part", "move-face-direct", "move-corner", "move-edge"}
NATIVE = re.compile(r'<a\b[^>]*\bclass="[^"]*\bnative-capture\b[^"]*"[^>]*>.*?</a>', re.S)
ASSET = re.compile(r'assets/([a-z0-9-]+)\.webp(?:\?v=[\w.-]+)?')


def digest(path):
    return sha256(path.read_bytes()).hexdigest()


def check(valid, error):
    if not valid:
        raise ValueError(error)


def coverage(rows):
    names = {r["id"] for r in rows}
    check(len(names) == len(rows) == 22 and DETAILS <= names, "Expected 22 distinct homepage recipes")
    links = NATIVE.findall((SITE / "index.html").read_text())
    check(len(links) == len(names), "Homepage capture count differs from recipes")
    for link in links:
        assets = ASSET.findall(link)
        check(len(assets) == 2, f"Expected native link and thumbnail in {link}")
        name, thumb = assets
        check(name in names, f"Unexpected or repeated homepage capture {name}")
        names.remove(name)
        check(thumb == (name + "-detail" if name in DETAILS else name), f"Wrong thumbnail for {name}")
    return {r["id"] for r in rows} | {name + "-detail" for name in DETAILS}


def evidence(folder, rows):
    names = {r["id"] for r in rows}
    for ext in ("png", "json"):
        got = {p.stem for p in folder.glob("*." + ext)}
        check(got == names, f"Missing or unexpected {ext} files: {sorted(names ^ got)}")
    hashes = {}
    for row in rows:
        name = row["id"]
        path = folder / f"{name}.json"
        state = json.loads(path.read_text())
        for key in ("id", "fixture", "steps", "expected"):
            check(row[key] == state[key], f"{name}: stale {key} evidence")
        mode = row["mode"]
        for label in row["expected"]:
            if label.startswith("@mode:"):
                mode = label[6:]
            elif label.startswith("@model:"):
                check(state["active"] and state["model"] == label[7:], f"{name}: wrong model tool")
            elif label == "@render":
                # The native capture command waits for the completed render before writing the PNG.
                check(mode == "Render", f"{name}: expected a rendered view")
            elif label in ("@preview", "@selection"):
                check(state[label[1:]], f"{name}: missing {label}")
            else:
                check(label in state["labels"], f"{name}: missing visible label {label}")
        check(state["mode"] == mode and not state["error"], f"{name}: wrong mode or failed preview")
        if row["mode"] in ("Model", "Simulation"):
            check(state["geometry"], f"{name}: missing native scene")
        if "bounds" in row:
            actual = state["geometry"]
            check(len(actual) == 2 and all(len(point) == 3 for point in actual)
                  and all(abs(a - b) < 1e-5 for x, y in zip(actual, row["bounds"])
                          for a, b in zip(x, y)), f"{name}: changed scene bounds")
        png = digest(folder / f"{name}.png")
        check(state["png_sha256"] == png, f"{name}: PNG differs from native evidence")
        hashes[name] = {"png": png, "state": digest(path)}
    return hashes


def encode(folder, stage, rows):
    from PIL import Image
    for row in rows:
        name = row["id"]
        with Image.open(folder / f"{name}.png", formats=["PNG"]) as image:
            check(image.size == (2720, 1720), f"{name}: wrong capture size {image.size}")
            if platform.system() == "Darwin":
                check_window_controls(image, name)
            image.save(stage / f"{name}.webp", quality=92, method=4)
            if name in DETAILS:
                # The four move demonstrations share a camera and viewport.
                detail = image.crop((600, 510, 2080, 1446)).resize((800, 506), Image.Resampling.LANCZOS)
                detail.save(stage / f"{name}-detail.webp", quality=92, method=4)


def image_hashes(folder, names):
    hashes = {name: digest(folder / f"{name}.webp") for name in sorted(names)}
    check(len(set(hashes.values())) == len(names), "Repeated screenshot in homepage set")
    return hashes


def links(hashes):
    def version(match):
        name = match[1]
        if name not in hashes:
            return match[0]
        return f"assets/{name}.webp?v={hashes[name][:12]}"

    changes = {}
    for path in SITE.iterdir():
        if path.suffix in (".html", ".js", ".mjs", ".css"):
            original = path.read_text()
            updated = ASSET.sub(version, original)
            if updated != original:
                changes[path] = updated
    return changes


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, help="published ToskCAD executable")
    parser.add_argument("--captures", type=Path, help="new output directory or previously captured batch")
    parser.add_argument("--verify", action="store_true", help="read-only verification")
    args = parser.parse_args()
    if args.binary and args.verify:
        parser.error("--verify cannot run a binary")
    if not (args.binary or args.captures or args.verify):
        parser.error("supply --binary, --captures or --verify")
    rows = json.loads(MANIFEST.read_text())
    names = coverage(rows)
    recipe_hash = digest(MANIFEST)
    if args.verify:
        index = json.loads(INDEX.read_text())
        check(index["recipes"] == recipe_hash, "Stale homepage recipes")
        check(set(index["captures"]) == {row["id"] for row in rows}, "Incomplete capture evidence")
        for name, pair in index["captures"].items():
            check(set(pair) == {"png", "state"} and
                  all(re.fullmatch(r"[a-f0-9]{64}", value) for value in pair.values()),
                  f"{name}: malformed source hashes")
        if args.captures:
            check(index["captures"] == evidence(args.captures, rows), "Different source batch")
        hashes = image_hashes(SITE / "assets", names)
        check(index["images"] == hashes, "Stale or substituted homepage images")
        check(not links(hashes), "Stale homepage image references")
        print(f"Verified {len(names)} homepage images and cache keys")
        return

    with TemporaryDirectory(prefix="toskcad-home-") as tmp:
        folder = args.captures.resolve() if args.captures else Path(tmp) / "native"
        if args.binary:
            subprocess.run([args.binary.resolve(strict=True), "--capture", MANIFEST, folder],
                           cwd=ROOT, check=True)
        captures = evidence(folder, rows)
        stage = Path(tmp) / "encoded"
        stage.mkdir()
        encode(folder, stage, rows)
        hashes = image_hashes(stage, names)
        changes = links(hashes)
        index = {"recipes": recipe_hash, "images": hashes, "captures": captures}
        # Only touch the published site after validating the entire batch.
        shutil.copytree(stage, SITE / "assets", dirs_exist_ok=True)
        for path, html in changes.items():
            path.write_text(html)
        INDEX.write_text(json.dumps(index, indent=2) + "\n")
        print(f"Published {len(names)} homepage images from {len(captures)} native captures")


if __name__ == "__main__":
    main()
