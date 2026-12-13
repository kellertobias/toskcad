#!/usr/bin/env python3
"""Compose website WebPs from named native screenshot inputs.

Usage: python3 tools/website-screenshots.py [CAPTURE_DIR] [--output DIRECTORY]
Requires Pillow. All inputs are actual 2720 × 1720 native window captures.
"""
import argparse
from pathlib import Path

from PIL import Image, ImageDraw

SIZE = (2720, 1720)
INK = "#091f2e"


def window(path):
    with Image.open(path) as source:
        if source.size != SIZE:
            raise ValueError(f"{path}: expected a {SIZE[0]} × {SIZE[1]} native capture")
        image = source.convert("RGB")
    draw = ImageDraw.Draw(image)
    draw.rectangle((9, 15, 162, 65), fill=image.getpixel((190, 14)))
    mask = Image.new("L", SIZE)
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, 2719, 1719), radius=37, fill=255)
    image = Image.composite(image, Image.new("RGB", SIZE, INK), mask)
    draw = ImageDraw.Draw(image)
    for x, color in [(38, "#ff5f57"), (72, "#febc2e"), (106, "#28c840")]:
        draw.ellipse((x - 10, 30, x + 10, 50), fill=color)
    return image


def patch(image, bounds, offset):
    left, top, right, bottom = bounds
    x, y = offset
    image.paste(image.crop((left + x, top + y, right + x, bottom + y)), (left, top))


def zoom_view(image, bounds, source):
    left, top, right, bottom = bounds
    viewport = image.crop(source).resize((right - left, bottom - top), Image.Resampling.LANCZOS)
    image.paste(viewport, (left, top))


def ribbon_inset(image, boxes):
    width, height = image.size
    shade = Image.new("L", (272, 172))
    shade.putdata([
        round(76.5 * max(0, 1 - ((x / 114) ** 2 + ((172 - y) / 65) ** 2) ** 0.5) ** 1.35)
        for y in range(172) for x in range(272)
    ])
    pieces = [image.crop(box) for box in boxes]
    image.paste((3, 13, 22), (0, 0, width, height), shade.resize(image.size, Image.Resampling.BILINEAR))
    strip = Image.new("RGB", (sum(piece.width for piece in pieces) + 16 * (len(pieces) - 1), max(piece.height for piece in pieces)), "#080c12")
    x = 0
    for piece in pieces:
        strip.paste(piece, (x, 0))
        x += piece.width + 16
    scale = min(1.43, 710 / strip.width)
    strip = strip.resize((round(strip.width * scale), round(strip.height * scale)), Image.Resampling.LANCZOS)
    card = Image.new("RGB", (strip.width + 78, strip.height + 36), "#101824")
    card.paste(strip, (39, 18))
    mask = Image.new("L", card.size)
    bounds = (0, 0, card.width - 1, card.height - 1)
    ImageDraw.Draw(mask).rounded_rectangle(bounds, radius=15, fill=255)
    ImageDraw.Draw(card).rounded_rectangle((1, 1, card.width - 2, card.height - 2), radius=15, outline="#6598b5", width=3)
    position = (102, height - 210 - card.height)
    image.paste(Image.new("RGB", card.size, "#030810"), (position[0] + 9, position[1] + 12), mask)
    image.paste(card, position, mask)


def encode(image, output, name):
    image.save(output / f"{name}.webp", quality=92, method=6)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    root = Path(__file__).resolve().parents[1]
    parser.add_argument("captures", nargs="?", type=Path, default=root / "tools/fixtures/website-screenshots")
    parser.add_argument("--output", type=Path, default=root / "website/assets")
    parser.add_argument("--move-face", action="store_true", help="Build just the direct face example")
    args = parser.parse_args()
    if args.move_face:
        face = window(args.captures / "move-face-1360x860-2x.png")
        args.output.mkdir(parents=True, exist_ok=True)
        encode(face, args.output, "move-face-direct")
        detail = face.crop((600, 510, 2080, 1446)).resize((800, 506), Image.Resampling.LANCZOS)
        encode(detail, args.output, "move-face-direct-detail")
        return
    names = ("workshop", "apartment", "drill-guide", "cylinder", "sketch-select")
    images = {name: window(args.captures / f"{name}.png") for name in names}
    args.output.mkdir(parents=True, exist_ok=True)

    hero = images["workshop"]
    patch(hero, (1394, 1652, 1470, 1716), (110, 0))
    zoom_view(hero, (474, 341, 2219, 1647), (677, 721, 1588, 1403))
    encode(hero, args.output, "workshop-in-app")

    apartment = images["apartment"]
    # The native camera frames the scene. Keep the floor list and origin marker in view.
    encode(apartment, args.output, "apartment-reference")

    drill = images["drill-guide"]
    patch(drill, (1394, 1652, 1470, 1716), (110, 0))
    ribbon_inset(drill, [(319, 161, 626, 284), (1565, 161, 1728, 284)])
    encode(drill, args.output, "drill-guide-sketch")

    cylinder = images["cylinder"]
    patch(cylinder, (1394, 1652, 1470, 1716), (110, 0))
    encode(cylinder, args.output, "manual-cylinder")

    sketch = images["sketch-select"]
    patch(sketch, (1394, 1652, 1470, 1716), (110, 0))
    encode(sketch, args.output, "manual-sketch-select")


if __name__ == "__main__":
    main()
