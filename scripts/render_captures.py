#!/usr/bin/env python3
"""Render selected deterministic capture renders to PNG screenshots.

Reads the final-renders.json produced by the ignored capture test
(ANTISLOP_CAPTURE_DIR=... ./cargo.sh test --lib lean::tui::capture::export_catalog
-- --exact --ignored --test-threads=1) and paints the chosen fixture/geometry
pairs to docs/images as the project README screenshots.

Usage:
  python3 scripts/render_captures.py RUN_DIR [--out DIR] [--only NAME ...]

Requires Pillow (any environment with `pip install pillow`).
"""
import argparse
import re
import sys
from pathlib import Path

import ijson
from PIL import Image, ImageDraw, ImageFont

CELL_W, CELL_H = 10, 20
FONT_CANDIDATES = (
    "/System/Library/Fonts/Menlo.ttc",
    "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
)

# (source fixture, geometry, output name) triples for the README screenshots.
SHOTS = [
    ("graph-ordinary", "large-160x50", "tui-canvas.png"),
    ("workbench-tab-diff", "large-160x50", "tui-workbench.png"),
    ("composer-broadcast", "large-160x50", "tui-direction.png"),
    ("interview-question", "large-160x50", "tui-question.png"),
    ("interview-scope", "large-160x50", "tui-scope.png"),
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


def load_font(size):
    for candidate in FONT_CANDIDATES:
        path = Path(candidate)
        if path.exists():
            return ImageFont.truetype(str(path), size)
    raise SystemExit("no monospaced font found; checked %s" % ", ".join(FONT_CANDIDATES))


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
        if "DIM" in modifiers or "FAINT" in modifiers:
            base = parse_color(cell.get("bg"), (25, 34, 38))
            fg = tuple((c + b) // 2 for c, b in zip(fg, base))
        x, y = cell["x"] * CELL_W, cell["y"] * CELL_H
        if bg != (25, 34, 38):
            draw.rectangle((x, y, x + CELL_W - 1, y + CELL_H - 1), fill=bg)
        if text == " " or text == "":
            continue
        face = font_bold if "BOLD" in modifiers else font
        draw.text((x + CELL_W // 2, y + CELL_H // 2), text, font=face, fill=fg, anchor="mm")
    return image


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run_dir", type=Path)
    parser.add_argument("--out", type=Path, default=Path("docs/images"))
    parser.add_argument("--only", nargs="*", default=None)
    args = parser.parse_args()

    catalog = args.run_dir / "final-renders.json"
    if not catalog.exists():
        raise SystemExit("missing %s; run the capture export first" % catalog)

    wanted = {f"{fixture}@{geometry}": name for fixture, geometry, name in SHOTS}
    if args.only:
        wanted = {k: v for k, v in wanted.items() if Path(v).name in args.only}

    font = load_font(17)
    font_bold = load_font(17)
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