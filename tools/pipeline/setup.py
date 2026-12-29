"""Explicit dependency installation; ordinary plans and checks never install tools."""

import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import urllib.request

from . import blender_addon
from .browser import install_browser
from .environment import development_python
from .model import ROOT
from .processes import blender, node, npm, run


def setup(args: list[str]) -> None:
    name, *flags = args
    if name == "node":
        run([*npm(), "ci"])
    elif name == "python":
        if development_python() == sys.executable:
            run([sys.executable, "-m", "venv", str(ROOT / ".venv")])
        run(
            [development_python(), "-m", "pip", "install", "-r", "requirements-dev.txt"]
        )
    elif name == "rust":
        config = tomllib.loads((ROOT / "rust-toolchain.toml").read_text())["toolchain"]
        run(
            [
                "rustup",
                "toolchain",
                "install",
                config["channel"],
                "--profile",
                config["profile"],
                "--component",
                ",".join(config["components"]),
                "--target",
                ",".join(config["targets"]),
            ]
        )
    elif name == "browser":
        if "--with-deps" in flags:
            run(
                [
                    node(),
                    "node_modules/playwright/cli.js",
                    "install-deps",
                    "chromium",
                ]
            )
        install_browser()
    elif name == "certificates":
        blender_addon.main(["certificate", *flags])
    elif name == "blender":
        target = blender_addon.extension_platform()
        if not target:
            raise ValueError("Blender setup requires Linux x64 or Apple Silicon macOS")
        try:
            # This leaf runs inside the executor's owned process tree.
            version = subprocess.run(
                [blender(), "--version"],
                capture_output=True,
                text=True,
                check=True,
                timeout=30,
            )
            installed = version.stdout.startswith("Blender 5.3.")
        except OSError, subprocess.SubprocessError:
            installed = False
        if not installed:
            if target != "linux-x64":
                raise ValueError(
                    "Install Blender 5.3 and set BLENDER_BIN to its executable"
                )
            config = json.loads((ROOT / "tools/pipeline/toolchains.json").read_text())[
                "blenderLinuxX64"
            ]
            parent = ROOT / "target/tools"
            parent.mkdir(parents=True, exist_ok=True)
            destination = parent / config["directory"]
            if (destination / "blender").is_file():
                raise ValueError(
                    "Expected Blender 5.3. Check BLENDER_BIN and the local installation."
                )
            with tempfile.TemporaryDirectory(
                prefix="blender-", dir=parent
            ) as temporary:
                archive = Path(temporary) / "blender.tar.xz"
                with (
                    urllib.request.urlopen(config["url"], timeout=60) as response,
                    archive.open("wb") as output,
                ):
                    shutil.copyfileobj(response, output)
                with archive.open("rb") as stream:
                    if (
                        hashlib.file_digest(stream, "sha256").hexdigest()
                        != config["sha256"]
                    ):
                        raise ValueError("Blender release checksum mismatch")
                with tarfile.open(archive) as source:
                    source.extractall(temporary, filter="data")
                (Path(temporary) / config["directory"]).rename(destination)
        blender_addon.prepare()
    else:
        raise ValueError(f"Unknown setup profile: {name}")
