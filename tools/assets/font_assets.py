"""Prepare shared font sources and convert the complete application fonts."""

import json
from pathlib import Path
import sys

from fontTools.ttLib import TTFont

from convert_surface_asset import convert_font, write_font_metrics
from font_sources import font_source, sources


APPLICATION_FONTS = (
    "shure-tech-mono",
    "noto-sans",
    "lilita-one",
    "saira-wide",
    "saira-text",
    "jetbrains-mono",
)


def main() -> None:
    output = Path(sys.argv[1])
    output.mkdir(parents=True, exist_ok=True)
    fonts = {name: font_source(name) for name in sources()}
    for name in APPLICATION_FONTS:
        convert_font(fonts[name], output / f"{name}.ippf")
        write_font_metrics(fonts[name], output / f"{name}.metrics.json")
    with TTFont(fonts["shure-tech-mono"]) as font:
        cmap = font.getBestCmap()
        metrics = {
            "unitsPerEm": font["head"].unitsPerEm,
            "ascent": font["hhea"].ascent,
            "advance": font["hmtx"].metrics[cmap[ord("M")]][0],
            "glyphs": {chr(code): font.getGlyphID(name) for code, name in cmap.items()},
        }
    (output / "shure-tech-mono.json").write_text(json.dumps(metrics) + "\n")


if __name__ == "__main__":
    main()
