"""Fetch the shared, checksum-pinned fonts into the ignored build cache."""

from dataclasses import dataclass
import hashlib
import json
from pathlib import Path
import shutil
import tempfile
import urllib.request

from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont

ROOT = Path(__file__).resolve().parents[2]


@dataclass(frozen=True)
class FontSource:
    version: str
    url: str
    sha256: str
    # A change to the downloaded font needs the checksum of its result.
    axes: dict[str, float] | None = None
    tabular_digits: bool = False
    line: dict[str, float] | None = None
    instance_sha256: str | None = None

    @property
    def changed(self) -> bool:
        return bool(self.axes or self.tabular_digits or self.line)


def sources() -> dict[str, FontSource]:
    manifest = json.loads((ROOT / "assets/fonts/sources.json").read_text())
    return {name: FontSource(**entry) for name, entry in manifest.items()}


def checksum(path: Path) -> str:
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def fetch_font(source: FontSource, destination: Path) -> Path:
    expected = source.instance_sha256 if source.changed else source.sha256
    if not expected:
        raise ValueError("A changed font requires a pinned checksum")
    if destination.is_file() and checksum(destination) == expected:
        return destination

    destination.parent.mkdir(parents=True, exist_ok=True)
    print(f"Fetching {destination.name} ({source.version})")
    with tempfile.TemporaryDirectory(
        prefix="font-", dir=destination.parent
    ) as temporary:
        downloaded = Path(temporary) / "source.ttf"
        with (
            urllib.request.urlopen(source.url, timeout=60) as response,
            downloaded.open("wb") as output,
        ):
            shutil.copyfileobj(response, output)
        if checksum(downloaded) != source.sha256:
            raise ValueError(f"Font source checksum mismatch: {source.url}")

        prepared = downloaded
        if source.changed:
            prepared = Path(temporary) / "instance.ttf"
            with TTFont(downloaded, recalcTimestamp=False) as font:
                if source.axes:
                    instantiateVariableFont(font, source.axes, inplace=True)
                if source.tabular_digits:
                    use_tabular_digits(font)
                if source.line:
                    set_line(font, source.line)
                font.save(prepared)
        if checksum(prepared) != expected:
            raise ValueError(f"Font instance checksum mismatch: {source.url}")
        prepared.replace(destination)
    return destination


def use_tabular_digits(font: TTFont) -> None:
    """Map the digits to the font's equally wide ones, so numbers line up."""
    table = font["GSUB"].table
    tabular: dict[str, str] = {}
    for record in table.FeatureList.FeatureRecord:
        if record.FeatureTag == "tnum":
            for index in record.Feature.LookupListIndex:
                for subtable in table.LookupList.Lookup[index].SubTable:
                    tabular |= getattr(subtable, "ExtSubTable", subtable).mapping
    for cmap in font["cmap"].tables:
        for digit in map(ord, "0123456789"):
            if cmap.isUnicode() and digit in cmap.cmap:
                cmap.cmap[digit] = tabular.get(cmap.cmap[digit], cmap.cmap[digit])


def set_line(font: TTFont, line: dict[str, float]) -> None:
    """Set where a line's baseline sits and how high it is, in ems."""
    metrics = font["hhea"]
    em = font["head"].unitsPerEm
    metrics.ascent = round(line["ascent"] * em)
    metrics.descent = round(line["descent"] * em)
    metrics.lineGap = 0


def font_source(name: str) -> Path:
    return fetch_font(sources()[name], ROOT / "target/font-sources" / f"{name}.ttf")
