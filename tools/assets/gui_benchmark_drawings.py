"""Build the GUI rendering benchmark's waveform through the standard converter."""

from pathlib import Path
import sys

from convert_surface_asset import convert_svg


def main() -> None:
    output = Path(sys.argv[1])
    output.mkdir(parents=True, exist_ok=True)
    source = (
        Path(__file__).resolve().parents[2] / "tests/performance/fixtures/waveform.svg"
    )
    convert_svg(source, output / "waveform.ippd", 0.001)


if __name__ == "__main__":
    main()
