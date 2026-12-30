#!/usr/bin/env python3
"""Render selected deterministic capture renders to PNG screenshots.

Reads the final-renders.json produced by the ignored capture test
(ANTISLOP_CAPTURE_DIR=... ./cargo.sh test --lib lean::tui::capture::export_catalog
-- --exact --ignored --test-threads=1) and paints the chosen fixture/geometry
pairs to docs/images as the project README screenshots.

Usage:
  python3 scripts/render_captures.py RUN_DIR [--out DIR] [--only NAME ...]

Requires Pillow and ijson (any environment with `pip install pillow ijson`).
"""
import argparse
import re
from pathlib import Path

import ijson
from PIL import Image, ImageDraw, ImageFont

CELL_W, CELL_H = 10, 20
# The regular and the bold face of each font: its file and its number in there.
FONT_CANDIDATES = (
    (("/System/Library/Fonts/Menlo.ttc", 0), ("/System/Library/Fonts/Menlo.ttc", 1)),
    (
        ("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf", 0),
        ("/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf", 0),
    ),
)

# (source fixture, geometry, output name) triples for the README screenshots.
SHOTS = [
    ("graph-ordinary", "large-160x50", "tui-canvas.png"),
    ("workbench-tab-diff", "large-160x50", "tui-workbench.png"),
    ("composer-broadcast", "large-160x50", "tui-direction.png"),
    ("interview-question", "large-160x50", "tui-question.png"),
    ("interview-scope", "large-160x50", "tui-scope.png"),
    ("agents-of-a-scope", "large-160x50", "tui-agents.png"),
    ("plan-view", "large-160x50", "tui-plan.png"),
]

# Glyphs missing from Menlo; substituted with ASCII equivalents.
GLYPH_FALLBACKS = {"\u2016": "||"}

RGB = re.compile(r"Rgb\((\d+),\s*(\d+),\s*(\d+)\)")


def parse_color(value, default):
    match = RGB.match(value or "")
    if not match:
        return default
    return tuple(int(match.group(i)) for i in (1, 2, 3))


def load_fonts(size):
    """The regular and the bold face of the first font that is installed."""
    for faces in FONT_CANDIDATES:
        if all(Path(path).exists() for path, _ in faces):
            return [ImageFont.truetype(path, size, index=index) for path, index in faces]
    checked = ", ".join(path for faces in FONT_CANDIDATES for path, _ in faces)
    raise SystemExit(f"no monospaced font found; checked {checked}")


def render(cells, width, height, font, font_bold):
    image = Image.new("RGB", (width * CELL_W, height * CELL_H), (25, 34, 38))
    draw = ImageDraw.Draw(image)
    fallback = (231, 237, 235)
    for cell in cells:
        text = cell.get("text") or " "
        text = "".join(GLYPH_FALLBACKS.get(ch, ch) for ch in text)
        modifiers = cell.get("modifiers") or "NONE"
        fg = parse_color(cell.get("fg"), fallback)
        bg = parse_color(cell.get("bg"), (25, 34, 38))
        if "REVERSED" in modifiers:
            fg, bg = bg, fg
        if "DIM" in modifiers:
            base = parse_color(cell.get("bg"), (25, 34, 38))
            fg = tuple((c + b) // 2 for c, b in zip(fg, base))
        x, y = cell["x"] * CELL_W, cell["y"] * CELL_H
        if bg != (25, 34, 38):
            draw.rectangle((x, y, x + CELL_W - 1, y + CELL_H - 1), fill=bg)
        if text == " ":
            continue
        face = font_bold if "BOLD" in modifiers else font
        draw.text((x + CELL_W // 2, y + CELL_H // 2), text, font=face, fill=fg, anchor="mm")
    return image


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run_dir", type=Path)
    parser.add_argument("--out", type=Path, default=Path("docs/images"))
    names = [name for _, _, name in SHOTS]
    parser.add_argument("--only", nargs="+", choices=names, metavar="NAME", help="of " + ", ".join(names))
    args = parser.parse_args()

    catalog = args.run_dir / "final-renders.json"
    if not catalog.exists():
        raise SystemExit("missing %s; run the capture export first" % catalog)

    wanted = {f"{fixture}@{geometry}": name for fixture, geometry, name in SHOTS}
    if args.only:
        wanted = {k: v for k, v in wanted.items() if v in args.only}

    font, font_bold = load_fonts(17)
    with catalog.open("rb") as stream:
        for record in ijson.items(stream, "renders.item"):
            sample = record.get("sample")
            if sample not in wanted:
                continue
            output = args.out / wanted[sample]
            image = render(record["cells"], record["width"], record["height"], font, font_bold)
            args.out.mkdir(parents=True, exist_ok=True)
            image.save(output)
            print("wrote", output)
            del wanted[sample]
            if not wanted:
                break
    if wanted:
        raise SystemExit("missing renders for: %s" % ", ".join(wanted))


if __name__ == "__main__":
    main()
