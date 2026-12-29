"""Build, launch and obtain reproducible inputs for the Blender integration."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import zipfile

from .model import ROOT
from .processes import blender

OUTPUT = ROOT / "target/blender"
SOURCE = ROOT / "integrations/blender/ipp_blender"
WHEELS = OUTPUT / "wheels"
PLATFORMS = {
    ("Linux", "x86_64"): "linux-x64",
    ("Darwin", "arm64"): "macos-arm64",
}


def extension_platform() -> str | None:
    # Catalog discovery must also work on machines that cannot package the addon.
    return PLATFORMS.get((platform.system(), platform.machine()))


def archive_path() -> Path:
    return OUTPUT / f"ipp_blender-0.1.0-{extension_platform() or 'unsupported'}.zip"


def wheel_lock() -> dict[str, str]:
    target = extension_platform()
    if not target:
        raise ValueError("Blender packaging requires Linux x64 or Apple Silicon macOS")
    return json.loads((SOURCE.parent / f"wheels-{target}.json").read_text())


def verify_wheels(lock: dict[str, str]) -> None:
    for name, digest in lock.items():
        if hashlib.sha256((WHEELS / name).read_bytes()).hexdigest() != digest:
            raise ValueError(f"Wheel checksum mismatch: {name}")


def prepare() -> dict[str, str]:
    lock = wheel_lock()
    WHEELS.mkdir(parents=True, exist_ok=True)
    if not all((WHEELS / name).is_file() for name in lock):
        subprocess.run(
            [
                sys.executable,
                "-m",
                "pip",
                "download",
                "--dest",
                str(WHEELS),
                "--python-version",
                "3.13",
                "--only-binary=:all:",
                "-r",
                str(ROOT / "integrations/blender/requirements.txt"),
            ],
            check=True,
        )
    verify_wheels(lock)
    dependencies = OUTPUT / "dependencies"
    dependencies.mkdir(parents=True, exist_ok=True)
    for name in lock:
        with zipfile.ZipFile(WHEELS / name) as archive:
            archive.extractall(dependencies)
    return lock


def package() -> None:
    lock = prepare()
    manifest = (SOURCE / "blender_manifest.toml").read_text()
    # Top-level wheel/platform keys must precede the permissions table.
    metadata = (
        f'platforms = ["{extension_platform()}"]\nwheels = [\n'
        + "".join(f'  "./wheels/{name}",\n' for name in lock)
        + "]\n\n"
    )
    manifest = manifest.replace("[permissions]", metadata + "[permissions]")
    destination = archive_path()
    with zipfile.ZipFile(destination, "w", zipfile.ZIP_DEFLATED) as archive:
        for path in SOURCE.rglob("*"):
            if (
                path.is_file()
                and "__pycache__" not in path.parts
                and path.name != "blender_manifest.toml"
            ):
                archive.write(path, path.relative_to(SOURCE))
        archive.writestr("blender_manifest.toml", manifest)
        for name in lock:
            archive.write(WHEELS / name, f"wheels/{name}")
    print(destination)


def certificate(args: argparse.Namespace) -> None:
    executable = os.environ.get("MKCERT_BIN") or shutil.which("mkcert")
    if not executable:
        raise SystemExit(
            "Install mkcert (https://github.com/FiloSottile/mkcert), then rerun python tools/ipp.py setup certificates. Artists use the addon's automatic certificate instead."
        )
    directory = Path(args.directory).resolve()
    directory.mkdir(parents=True, exist_ok=True, mode=0o700)
    environment = dict(os.environ)
    environment.setdefault("CAROOT", str(Path.home() / ".local/share/ipp/blender-ca"))
    cert, key = directory / "localhost.pem", directory / "localhost-key.pem"
    if args.install_trust:
        subprocess.run([executable, "-install"], env=environment, check=True)
    if not cert.exists() and not key.exists():
        subprocess.run(
            [
                executable,
                "-cert-file",
                str(cert),
                "-key-file",
                str(key),
                "localhost",
                "127.0.0.1",
                "::1",
            ],
            env=environment,
            check=True,
        )
        key.chmod(0o600)
    if not cert.is_file() or not key.is_file():
        raise SystemExit(
            "Incomplete configured credentials; restore the missing file or select a new directory"
        )
    print(json.dumps({"certificate": str(cert), "private_key": str(key)}, indent=2))
    print(
        "Configure these paths in the addon, or pass --certificate and --private-key after python tools/ipp.py dev blender --args."
    )
    print(
        "For browser trust, rerun python tools/ipp.py setup certificates --install-trust once in the browser's environment."
    )


def main(argv: list[str]) -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("prepare")
    commands.add_parser("package")
    cert = commands.add_parser("certificate")
    cert.add_argument("--directory", default=str(OUTPUT / "certificates"))
    cert.add_argument("--install-trust", action="store_true")
    commands.add_parser("serve", add_help=False)
    args, remaining = parser.parse_known_args(argv)
    if args.command == "serve":
        if not (OUTPUT / "dependencies/aiohttp").is_dir():
            raise SystemExit("Run python tools/ipp.py setup blender first")
        os.execv(
            blender(),
            [
                blender(),
                "--background",
                "--factory-startup",
                "--python-exit-code",
                "1",
                "--python",
                str(ROOT / "integrations/blender/run_background.py"),
                "--",
                *remaining,
            ],
        )
    if remaining:
        parser.error(f"Unexpected arguments: {remaining}")
    if args.command == "prepare":
        prepare()
    elif args.command == "package":
        package()
    elif args.command == "certificate":
        certificate(args)
