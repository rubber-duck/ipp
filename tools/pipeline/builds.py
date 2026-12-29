"""Target compilation and generation; Node operations never schedule prerequisites."""

from contextlib import contextmanager
import json
import os
from pathlib import Path
import shutil
import sys
import tempfile
import tomllib
import subprocess
from typing import Iterator

from .artifacts import digest, source_identity, write_json
from .catalog import PRODUCT_SCRIPTS, PROFILES, ProductScript
from .model import ROOT
from .processes import node, run
from .environment import development_python


def cargo(*args: str, output: Path | None = None) -> None:
    run(["cargo", *args, "--locked"], output=output)


def target(action: str, *args: str | Path) -> None:
    run([node(), "tools/build/target.mjs", action, *(str(arg) for arg in args)])


def compile_client(directory: Path, contract: Path) -> None:
    source = directory / "generated.ts"
    run(
        [
            "cargo",
            "run",
            "--quiet",
            "-p",
            "ipp-schema-gen",
            "--locked",
            "--",
            str(contract),
            str(source),
        ]
    )
    target("support", directory)
    run(
        [
            node(),
            "node_modules/typescript/bin/tsc",
            "--ignoreConfig",
            "--strict",
            "--target",
            "ES2023",
            "--module",
            "NodeNext",
            "--moduleResolution",
            "NodeNext",
            "--lib",
            "ES2023,DOM",
            str(source),
        ]
    )


@contextmanager
def product(destination: Path) -> Iterator[Path]:
    """Build in isolation, then swap a verified product while holding the pipeline lock."""
    destination.parent.mkdir(parents=True, exist_ok=True)
    temporary = Path(
        tempfile.mkdtemp(prefix=f".{destination.name}-", dir=destination.parent)
    )
    previous = destination.with_name(f".{destination.name}-previous-{os.getpid()}")
    try:
        yield temporary
        # Reports name the published files, never the transient preparation directory.
        replacements = (
            (str(temporary), str(destination)),
            (temporary.as_posix(), destination.as_posix()),
            (str(temporary.relative_to(ROOT)), str(destination.relative_to(ROOT))),
            (
                temporary.relative_to(ROOT).as_posix(),
                destination.relative_to(ROOT).as_posix(),
            ),
        )

        def published_paths(value: object) -> object:
            if isinstance(value, str):
                for source, target in replacements:
                    value = value.replace(source, target)
            elif isinstance(value, list):
                return [published_paths(item) for item in value]
            elif isinstance(value, dict):
                return {key: published_paths(item) for key, item in value.items()}
            return value

        for report in temporary.rglob("*.json"):
            if report.name.endswith("report.json"):
                write_json(report, published_paths(json.loads(report.read_text())))
        if destination.exists():
            destination.rename(previous)
        try:
            temporary.rename(destination)
        except BaseException:
            if previous.exists():
                previous.rename(destination)
            raise
        if previous.exists():
            shutil.rmtree(previous)
    finally:
        if temporary.exists():
            shutil.rmtree(temporary)


def wasm(features: list[str], profile: str, directory: Path) -> None:
    """Compile the shipped runtime once and read its contract from that module."""
    cargo(
        "build",
        "-p",
        "ipp-wasm",
        "--target",
        "wasm32-unknown-unknown",
        "--profile",
        profile,
        *(["--features", ",".join(features)] if features else []),
    )
    compiled = ROOT / "target/wasm32-unknown-unknown" / profile / "ipp_wasm.wasm"
    if "webgpu" in features:
        # Generate bindings with the exact version used by the runtime.
        tool_root = ROOT / "target/browser-tools"
        bindgen = (
            tool_root
            / "bin"
            / ("wasm-bindgen.exe" if os.name == "nt" else "wasm-bindgen")
        )
        version = tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"][
            "dependencies"
        ]["wasm-bindgen"]["version"].removeprefix("=")
        if (
            not bindgen.exists()
            or subprocess.check_output([bindgen, "--version"], text=True).strip()
            != f"wasm-bindgen {version}"
        ):
            cargo(
                "install",
                "--root",
                str(tool_root),
                "--version",
                f"={version}",
                "wasm-bindgen-cli",
            )
        run(
            [
                str(bindgen),
                "--target",
                "bundler",
                "--no-typescript",
                "--out-name",
                "bindings",
                "--out-dir",
                str(directory),
                str(compiled),
            ]
        )
        (directory / "bindings.js").unlink()
        (directory / "bindings_bg.wasm").rename(directory / "runtime.wasm")
    else:
        shutil.copy2(compiled, directory / "runtime.wasm")
    target("export", directory / "runtime.wasm", directory / "contract.bin")


def browser(name: str) -> None:
    configuration = PROFILES["browser"][name]
    with product(ROOT / "target/browser-build" / name) as directory:
        wasm(configuration["features"], "release-small", directory)
        compile_client(directory, directory / "contract.bin")
        request = directory / "request.json"
        write_json(
            request,
            {"configuration": name, **configuration, "directory": str(directory)},
        )
        run([node(), "tools/build/verify-browser.mjs", str(request)])
        request.unlink()
        write_json(
            directory / "build-identity.json",
            {
                "source": source_identity(ROOT),
                "profile": "release-small",
                "features": configuration["features"],
                "instrumented": "instrumentation" in configuration["features"],
                "runtime": digest(directory / "runtime.wasm"),
                "contract": digest(directory / "contract.bin"),
            },
        )


def native_contract(output: Path, *, release: bool = False) -> None:
    """Export the native target contract; instrumentation never changes it."""
    cargo(
        "run",
        "--quiet",
        "-p",
        "ipp-protocol",
        "--example",
        "export_contract",
        *(["--release"] if release else []),
        output=output,
    )


def protocol_client_tools(directory: Path) -> None:
    """Pin the exporter result and generator outside Cargo's mutable output tree."""
    native_contract(directory / "native.contract")
    messages = directory / "cargo.jsonl"
    cargo(
        "build",
        "-p",
        "ipp-schema-gen",
        "--bin",
        "ipp-schema-gen",
        "--message-format=json-render-diagnostics",
        output=messages,
    )
    for line in messages.read_text().splitlines():
        artifact = json.loads(line)
        if (
            artifact["reason"] == "compiler-artifact"
            and artifact["target"]["name"] == "ipp-schema-gen"
            and artifact["executable"]
        ):
            shutil.copy2(artifact["executable"], directory)
            messages.unlink()
            return
    raise RuntimeError("Cargo did not report the ipp-schema-gen executable")


def native_host(directory: Path, features: list[str], *, release: bool = False) -> None:
    flags = ["--release"] if release else []
    cargo(
        "build",
        "-p",
        "ipp-server",
        *(["--features", ",".join(features)] if features else []),
        *flags,
    )
    executable = "ipp-server.exe" if os.name == "nt" else "ipp-server"
    shutil.copy2(
        ROOT / "target" / ("release" if release else "debug") / executable,
        directory / executable,
    )
    native_contract(directory / "contract.bin", release=release)


def gles_host(directory: Path, instrumentation: bool, *, release: bool = False) -> None:
    """The presenting GLES testing host of ipp-server, its contract and client.

    The instrumentation build honours the testing controls; the normal one is the
    build timing runs measure.
    """
    profile = "release" if release else "gles-test"
    cargo(
        "build",
        "-p",
        "ipp-server",
        "--example",
        "gles_host",
        "--profile",
        profile,
        *(["--features", "instrumentation"] if instrumentation else []),
    )
    suffix = ".exe" if os.name == "nt" else ""
    shutil.copy2(
        ROOT / "target" / profile / f"examples/gles_host{suffix}",
        directory / f"gles_host{suffix}",
    )
    if sys.platform == "darwin":
        run(
            [
                "xcrun",
                "clang",
                "-dynamiclib",
                "-install_name",
                "@rpath/libipp-window.dylib",
                "-fobjc-arc",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-Wno-unused-parameter",
                "-framework",
                "AppKit",
                "-framework",
                "QuartzCore",
                *(["-DIPP_INSTRUMENTATION"] if instrumentation else []),
                "crates/ipp-server/examples/window/macos.m",
                "-o",
                str(directory / "libipp-window.dylib"),
            ]
        )
    native_contract(directory / "contract.bin", release=release)
    compile_client(directory, directory / "contract.bin")


def native_render_host(directory: Path, package: str, instrumentation: bool) -> None:
    """Build a native renderer distribution and its generated native client."""
    cargo(
        "build",
        "-p",
        package,
        "--release",
        *(["--features", "instrumentation"] if instrumentation else []),
    )
    shutil.copy2(ROOT / "target/release" / package, directory / package)
    native_contract(directory / "contract.bin", release=True)
    compile_client(directory, directory / "contract.bin")


def baseline_native() -> None:
    artifacts = ROOT / "target/integration-artifacts"
    with product(artifacts / "native") as native:
        native_host(native, [])
        with product(artifacts / "client") as client:
            compile_client(client, native / "contract.bin")
        shutil.copy2(native / "contract.bin", artifacts / "native.contract")


def world_hosts(release: bool = False) -> None:
    destination = "target/scaling-host-build" if release else "target/world-host-build"
    features: list[str] = []
    with product(ROOT / destination) as output:
        for name in ["native"] if release else ["native", "wasm"]:
            directory = output / name
            directory.mkdir()
            if name == "native":
                native_host(directory, features, release=release)
            else:
                # Tests start this runtime in many workers: keep debug
                # assertions and overflow checks, drop the unused debuginfo.
                wasm(features, "wasm-dev", directory)
            compile_client(directory, directory / "contract.bin")
            target("world", directory, name)


def builtin_exporter() -> None:
    cargo(
        "build",
        "-p",
        "ipp-core",
        "--example",
        "export_builtin",
    )
    executable = "export_builtin.exe" if os.name == "nt" else "export_builtin"
    with product(ROOT / "target/builtin-exporter") as directory:
        shutil.copy2(
            ROOT / "target/debug/examples" / executable, directory / executable
        )


def skinning() -> None:
    executable = (
        ROOT
        / "target/builtin-exporter"
        / ("export_builtin.exe" if os.name == "nt" else "export_builtin")
    )
    with product(ROOT / "target/skinning-build") as directory:
        for kind, uri, name in (
            ("mesh", "ipp://mesh/rig-strip", "rig.mesh"),
            ("skeleton", "ipp://skeleton/rig-strip", "rig.skeleton"),
            ("skin", "ipp://skin/rig-strip", "rig.skin"),
            ("pose", "ipp://pose/rig-strip-bent", "bent.pose"),
        ):
            run([str(executable), kind, uri], output=directory / name)


def script_product(entry: ProductScript) -> None:
    with product(ROOT / entry.destination) as directory:
        if entry.runner == "python":
            run([development_python(), entry.script, *entry.arguments, str(directory)])
        elif entry.runner == "typescript":
            run(
                [
                    node(),
                    "node_modules/typescript/bin/tsc",
                    "--project",
                    entry.script,
                    *entry.arguments,
                    "--outDir",
                    str(directory),
                ]
            )
        else:
            run(
                [node(), entry.script, *entry.arguments],
                env={"IPP_BUILD_OUTPUT": str(directory)},
            )


def build(name: str) -> None:
    """Prepare one `build:<name>` product; script products come from the catalog."""
    if name in PRODUCT_SCRIPTS:
        script_product(PRODUCT_SCRIPTS[name])
    elif name.startswith("browser:"):
        browser(name.removeprefix("browser:"))
    elif name == "cef-engine":
        from .cef_engine import build as cef_engine

        with product(ROOT / "target/cef-engine") as directory:
            cef_engine(directory)
    elif name == "native":
        baseline_native()
    elif name == "protocol-client-tools":
        with product(ROOT / "target" / name) as directory:
            protocol_client_tools(directory)
    elif name in ("gles-host", "gles-host-instrumentation"):
        with product(ROOT / "target" / name) as directory:
            gles_host(directory, name == "gles-host-instrumentation")
    elif name in (
        "metal-host",
        "metal-host-instrumentation",
        "webgpu-host",
        "webgpu-host-instrumentation",
    ):
        with product(ROOT / "target" / name) as directory:
            native_render_host(
                directory,
                f"ipp-{name.removesuffix('-instrumentation')}",
                name.endswith("-instrumentation"),
            )
    elif name in ("world-hosts", "scaling-host"):
        world_hosts(name == "scaling-host")
    elif name == "builtin-exporter":
        builtin_exporter()
    elif name == "skinning-fixtures":
        skinning()
    elif name == "blender-addon":
        from .processes import python_tool

        run(python_tool("tools/ipp.py", "_operation", "blender-addon", "package"))
    elif name == "lifecycle-probes":
        target(
            "bundle",
            "tests/runtime/pages/lifecycle-probes.ts",
            "target/browser-build/lifecycle-probes.js",
        )
    else:
        raise ValueError(f"Unknown build operation: {name}")


def verify_browser_identities() -> None:
    """Instrumentation and the renderer never change the WASM target contract."""
    hashes = {
        name: json.loads(
            (ROOT / "target/browser-build" / name / "build-report.json").read_text()
        )["schemaHash"]
        for name in PROFILES["browser"]
    }
    contract = json.loads(
        (ROOT / "target/integration-artifacts/contracts/target-report.json").read_text()
    )["wasm"]["hash"]
    for name, value in hashes.items():
        if value != contract:
            raise ValueError(
                f"Browser distribution {name} changed the WASM target contract"
            )
