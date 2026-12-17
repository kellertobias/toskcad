"""Check the title bar on a native still before publishing a Mac capture."""


def check_window_controls(image, name):
    # The header is 40 logical points high. Check centres, interior and
    # exterior on all four sides so tiny dots or a solid stripe cannot pass.
    scale = image.width / 1360
    for x, expected in zip((20, 40, 60), ((255, 95, 87), (255, 189, 46), (40, 200, 64))):
        for dx, dy in ((1, 0), (0, 1), (-1, 0), (0, -1)):
            for radius in (0, 4, 8):
                point = (round(scale * (x + dx * radius)), round(scale * (20 + dy * radius)))
                rgb = image.getpixel(point)[:3]
                matches = all(abs(a - b) <= 12 for a, b in zip(rgb, expected))
                if matches != (radius < 6):
                    raise ValueError(f"{name}: wrong macOS window control at {point}")
