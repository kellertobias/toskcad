#!/usr/bin/env python3
"""Regenerate the manual from the offscreen native application (requires Pillow and a GPU)."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from hashlib import sha256
from html import escape, unescape
import json
from pathlib import Path
import re
import runpy
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
TOOLS = ROOT / "tools"
MANIFEST = TOOLS / "manual-recipes.json"
MANUAL = ROOT / "website/manual.html"
COMPOSITOR = TOOLS / "website-screenshots.py"
window = runpy.run_path(str(COMPOSITOR))["window"]
ARTICLE = re.compile(r'<article class="manual-entry" id="feature-([a-z0-9-]+)".*?</article>', re.S)
FIGURE = re.compile(
    r'<h3 class="manual-subheading">(?:Inspector and preview|Tool in use)</h3>\s*<figure>.*?</figure>\s*',
    re.S,
)
COMMAND = '<h3 class="manual-subheading">Command line</h3>'


def digest(path):
    return sha256(path.read_bytes()).hexdigest()


def recipes(html):
    rows = json.loads(MANIFEST.read_text())
    features = ARTICLE.findall(html)
    if not features or len(set(features)) != len(features) or features != [r["id"] for r in rows]:
        raise ValueError("Recipes must match the manual feature IDs in order, exactly once")
    return rows


def encode(folder, stage, row):
    name = row["id"]
    state = json.loads((folder / f"{name}.json").read_text())
    for key in ("id", "steps", "fixture", "expected"):
        if row[key] != state[key]:
            raise ValueError(f"{name}: mismatched native evidence for {key}")
    for label in row["expected"]:
        if not label.startswith("@") and label not in state["labels"]:
            raise ValueError(f"{name}: missing visible label {label}")
    image = window(folder / f"{name}.png")
    target = stage / f"{name}.webp"
    # Preserve the 2x UI text and the full viewport. Do not patch the tool or its geometry.
    image.save(target, quality=88, method=4)
    return name, digest(target)


def illustrate(article, row, checksum):
    name = row["id"]
    article = FIGURE.sub("", article)
    if "<figure" in article or article.count(COMMAND) != 1:
        raise ValueError(f"{name}: expected one command section and no unmatched figure")
    title = unescape(re.search(r'<h3><a [^>]+>(.*?)</a></h3>', article)[1])
    path = f'assets/manual/{name}.webp?v={checksum[:12]}'
    label = row["expected"][0]
    detail = "" if label.casefold() == title.casefold() else f" · {label}"
    caption = escape(f"{title}{detail}")
    image = (
        '<h3 class="manual-subheading">Tool in use</h3>'
        f'<figure><a href="{path}"><img src="{path}" width="1360" height="860" '
        f'loading="lazy" decoding="async" alt="{caption}"></a>'
        f'<figcaption>{caption}</figcaption></figure>\n'
    )
    before, after = article.split(COMMAND)
    return before.rstrip() + "\n" + image + COMMAND + after


def publish(folder, stage, html, rows):
    stage.mkdir()
    with ThreadPoolExecutor(max_workers=4) as pool:
        hashes = dict(pool.map(lambda row: encode(folder, stage, row), rows))
    if len(set(hashes.values())) != len(rows):
        raise ValueError("Multiple recipes rendered the same screenshot")
    by_id = {row["id"]: row for row in rows}
    updated = ARTICLE.sub(lambda m: illustrate(m[0], by_id[m[1]], hashes[m[1]]), html)
    index = {"recipes": digest(MANIFEST), "images": hashes}
    # Leave the published set intact until every state and encoded image passed.
    shutil.copytree(stage, MANUAL.parent / "assets/manual", dirs_exist_ok=True)
    (TOOLS / "manual-screenshots.json").write_text(json.dumps(index, indent=2) + "\n")
    MANUAL.write_text(updated)


def render(folder, website):
    runner = ["cargo", "run", "--locked", "-p", "multicad-ui", "--example", "project_shell_review", "--"]
    subprocess.run([*runner, MANIFEST, folder, "--manual"], cwd=ROOT, check=True)
    if website:
        subprocess.run([*runner, "examples/apartment.tcd", folder, "--website-apartment"], cwd=ROOT, check=True)
        subprocess.run([*runner, "Move-face.tcd", folder, "--move-face"], cwd=ROOT, check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--website", action="store_true", help="Also rebuild the website examples")
    parser.add_argument("--render", type=Path, help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.render:
        render(args.render, args.website)
        return
    html = MANUAL.read_text()
    rows = recipes(html)
    with tempfile.TemporaryDirectory(prefix="toskcad-manual-") as directory:
        folder = Path(directory)
        command = ["node", TOOLS / "with-temporary-cargo-target.mjs", sys.executable,
                   Path(__file__).resolve(), "--render", folder]
        if args.website:
            command.append("--website")
        subprocess.run(command, cwd=ROOT, check=True)
        publish(folder, folder / "encoded", html, rows)
        if args.website:
            fixtures = TOOLS / "fixtures/website-screenshots"
            shutil.copyfile(folder / "apartment-1360x860-2x.png", fixtures / "apartment.png")
            subprocess.run([sys.executable, COMPOSITOR, fixtures], check=True)
            subprocess.run([sys.executable, COMPOSITOR, folder, "--move-face"], check=True)
    subprocess.run(["node", "--test", "tools/website-manual.test.mjs"], cwd=ROOT, check=True)


if __name__ == "__main__":
    main()
