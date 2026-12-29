"""The single build, suite and check catalog used by the CLI and CI."""

from dataclasses import dataclass
import sys
from typing import Literal

from . import blender_addon
from .model import ROOT, Task, select
from .processes import blender, node
from .environment import development_python
from .registries import GLES_CHECKS, PROFILES, SUITES, TEST_INPUTS


@dataclass(frozen=True)
class RegressionGroup:
    description: str
    suites: tuple[str, ...] = ()
    steps: tuple[str, ...] = ()


# Groups reference the maintained suites/checks; commands and prerequisites stay
# in their owning registries. Keep costly additions out of the explicit core set.
REGRESSION_GROUPS = {
    "runtime": RegressionGroup(
        "Worlds, lifecycle, persistence, animation, hierarchy and React through real transports",
        (
            "filesystem",
            "worlds",
            "lifecycle",
            "snapshots",
            "animation",
            "hierarchy",
            "command-streaming",
            "multiplex",
            "react",
            "react-attached",
            "headless-client",
            "datasets",
        ),
        (
            "test:physics:geometry",
            "test:physics:runtime",
            "test:presentation:host-wire",
            "test:asset-exports:cpu-native",
            "test:async-io:native-http",
        ),
    ),
    "browser": RegressionGroup(
        "Chromium worker/WASM transport and lifecycle",
        ("browser", "terminal", "html-canvas"),
        (
            "test:presentation:webgl",
            "test:presentation:webgl-production",
            "test:presentation:diagnostics",
            "test:gui-local:worker",
            "test:multiplex:worker-startup",
            "test:multiplex:task-scheduler",
            "test:async-io:generated-buffers",
            "test:multiplex:bulk-worker",
            "test:asset-exports:gpu-browser",
            "test:react-gui-authoring:worker",
        ),
    ),
    "rendering": RegressionGroup(
        "WebGL frames, cameras, geometry, materials, lighting, deformation and resource recovery",
        (
            "render",
            "lighting-profile",
            "cameras",
            "geometry",
            "custom-materials",
            "lighting",
            "particles",
            "mesh-poses",
            "textures",
            "shapes",
            "render-residency",
            "render-publications",
            "composed-queries",
        ),
        (
            "test:skinning:core",
            "test:dist/tests/rendering/skinning.test.js",
            "test:physics:webgl",
            "test:webgpu-camera:browser",
            "test:plots:ordering-webgpu",
            "test:host-profiling:browser",
            "test:gpu-profiling:browser",
            "test:gpu-profiling:webgpu",
            "test:canvas:lifecycle",
            "test:canvas:dom",
            "test:canvas:controller-webgl",
            "test:canvas:patch-oracle",
            "test:canvas:patch-render",
            "test:plots:core",
            "test:plots:interpolation-core",
            "test:plots:authoring",
            "test:plots:browser",
            "test:plots:dense-browser",
            "test:plots:fills-browser",
            "test:plots:fills-recovery-browser",
            "test:plots:views-browser",
            "test:plots:3d-browser",
            "test:plots:glass-2d-browser",
            "test:plots:glass-3d-browser",
            "test:plots:glass-lifecycle-browser",
            "test:plots:axis-browser",
            "test:plots:axis-gating-browser",
            "test:plots:percentage-browser",
            "test:react-gui-authoring:webgl",
            "test:react-gui-authoring:projected-advanced-webgl",
            "test:react-gui-authoring:projected-transitions-webgl",
            "test:react-gui-authoring:projected-recovery-webgl",
            "test:react-gui-authoring:sliders-webgl",
            "test:react-gui-authoring:slider-wheel-webgl",
            "test:presentation:webgl",
            "test:presentation:webgl-production",
            "test:presentation:diagnostics",
        ),
    ),
    "gui": RegressionGroup(
        "Surface/GUI state, input, retained rendering and Surface cache correctness",
        (
            "surfaces",
            "gui",
            "gui-composites",
            "gui-local",
            "gui-motion",
            "gui-agents",
            "gui-default-skin",
            "gui-glass-skin",
            "output-inclusion",
            "react-gui-authoring",
            "retained-gui",
            "surface-cache",
            "gui-stress",
        ),
        steps=(
            "test:plots:glass-2d-native",
            "test:plots:glass-2d-browser",
            "test:plots:glass-3d-native",
            "test:plots:glass-3d-browser",
            "test:plots:glass-lifecycle-native",
            "test:plots:glass-lifecycle-browser",
        ),
    ),
    "gallery": RegressionGroup(
        "Shared demo application, published assets and native scenes",
        (
            "gallery-site",
            "gallery-browser",
            "cockpit-browser",
            "gallery-cockpit",
            "native-gallery",
        ),
        steps=(
            "test:gallery-trace:exporter",
            "test:gallery-trace:browser",
        ),
    ),
    "blender": RegressionGroup(
        "Blender packaging, exports, streaming and browser presentation",
        ("blender", "blender-headless", "blender-disk-headless", "particles-blender"),
    ),
    "cef": RegressionGroup(
        "Accelerated CEF and WebKit HTML integration through native renderers",
        ("cef-surface", "native-cef", "metal-cef", "metal-webkit", "metal-browser"),
        steps=("check:cef-format", "check:cef-clippy", "check:cef-cache"),
    ),
    "gles": RegressionGroup(
        "All native GLES frame scenarios; requires configured EGL/GLES libraries",
        ("metal-camera", "webgpu-camera"),
        steps=(
            "test:physics:gles",
            "test:shared-host:native",
            "test:dist/tests/rendering/skinning.native.test.js",
            "test:resource-provider:loader",
            "test:native-window:macos",
            "test:asset-exports:gpu-native",
            *tuple(record["id"] for record in GLES_CHECKS),
            "test:canvas:controller-gles",
            "test:host-profiling:native-gles",
            "test:gallery-trace:native",
            "test:gpu-profiling:native",
            "test:presentation:native-gles",
            "test:react-gui-authoring:gles",
            "test:react-gui-authoring:projected-advanced-gles",
            "test:react-gui-authoring:projected-transitions-gles",
            "test:react-gui-authoring:projected-recovery-gles",
            "test:react-gui-authoring:sliders-gles",
            "test:react-gui-authoring:slider-wheel-gles",
            "test:plots:native",
            "test:plots:dense-native",
            "test:plots:fills-native",
            "test:plots:views-native",
            "test:plots:3d-native",
            "test:plots:ordering-metal",
            "test:plots:glass-2d-native",
            "test:plots:glass-3d-native",
            "test:plots:glass-lifecycle-native",
            "test:plots:axis-native",
            "test:plots:axis-gating-native",
            "test:plots:percentage-native",
        ),
    ),
    "matrix": RegressionGroup(
        "All-features Rust and WASM builds, target contracts and browser distribution identities",
        ("contracts",),
        (
            "test:rust:all-features",
            "check:clippy-all-features",
            "check:wasm-default",
            "check:wasm-all-features",
            "check:browser-identities",
            "check:distribution-sizes",
        ),
    ),
    "scaling": RegressionGroup(
        "Release-mode 1k/4k/16k mutation timings and operation counts", ("scaling",)
    ),
}


def operation(*args: str) -> tuple[str, ...]:
    return (sys.executable, "tools/ipp.py", "_operation", *args)


@dataclass(frozen=True)
class ProductScript:
    """A product one script writes into a staging directory for its destination.

    Node scripts read the staging directory from `IPP_BUILD_OUTPUT`; Python scripts
    run on the development interpreter and receive it as their last argument; a
    TypeScript project `script` is compiled into it with `--outDir`.
    """

    script: str
    destination: str
    arguments: tuple[str, ...] = ()
    runner: Literal["node", "python", "typescript"] = "node"


# `build:<name>` steps that only stage and run one script; `builds.build` runs the
# remaining steps' code.
PRODUCT_SCRIPTS = {
    "cef-demo-pages": ProductScript(
        "tools/products/cef-demo-pages.mjs", "target/cef-demo-pages"
    ),
    "html-canvas-fixtures": ProductScript(
        "tools/products/html-canvas-fixtures.mjs", "target/html-canvas"
    ),
    "client": ProductScript(
        "packages/ipp-client/tsconfig.build.json",
        "packages/ipp-client/dist",
        runner="typescript",
    ),
    "typescript": ProductScript("tsconfig.json", "dist", runner="typescript"),
    "headless-client": ProductScript(
        "tools/products/headless-client.mjs", "target/headless-client"
    ),
    "asset-rejection-tests": ProductScript(
        "tests/assets/tsconfig.asset-rejection-native.json",
        "target/asset-rejection-tests",
        runner="typescript",
    ),
    "react": ProductScript(
        "packages/ipp-react/tools/build.mjs", "packages/ipp-react/dist"
    ),
    "asset-rejection-worker-tests": ProductScript(
        "tests/assets/tsconfig.asset-rejection-worker.json",
        "target/asset-rejection-worker-tests",
        runner="typescript",
    ),
    "react-gui-authoring": ProductScript(
        "tests/react/gui-authoring/build.mjs", "target/react-gui-authoring"
    ),
    "react-attached": ProductScript(
        "tests/react/attached-world/build.mjs", "target/react-attached"
    ),
    "dataset-fixtures": ProductScript(
        "tools/products/dataset-fixtures.mjs", "target/datasets"
    ),
    "plots-fixtures": ProductScript(
        "tools/products/plots-fixtures.mjs", "target/plots"
    ),
    "transport-fixtures": ProductScript(
        "tools/products/transport-fixtures.mjs", "target/multiplex-tests"
    ),
    "composed-query-fixtures": ProductScript(
        "tools/products/composed-query-fixtures.mjs", "target/composed-queries"
    ),
    "gui-motion-fixtures": ProductScript(
        "tests/gui/motion/build.mjs", "target/gui-motion"
    ),
    "gui-agents-fixtures": ProductScript(
        "tests/gui/agents/build.mjs", "target/gui-agents"
    ),
    "gui-composites-fixtures": ProductScript(
        "tests/gui/composites/build.mjs", "target/gui-composites"
    ),
    "gui-default-skin-fixtures": ProductScript(
        "tests/gui/default-skin/build.mjs", "target/gui-default-skin"
    ),
    "gui-glass-skin-fixtures": ProductScript(
        "tests/gui/glass-skin/build.mjs", "target/gui-glass-skin"
    ),
    "gui-stress-fixtures": ProductScript(
        "tools/products/gui-stress-fixtures.mjs", "target/gui-stress"
    ),
    "worker-profiling-fixture": ProductScript(
        "tools/performance/performance.mjs", "target/worker-profiling", ("lighting",)
    ),
    "render-fixtures": ProductScript(
        "tools/products/render-fixtures.mjs", "target/render-fixtures"
    ),
    "gui-benchmark-drawings": ProductScript(
        "tools/assets/gui_benchmark_drawings.py",
        "target/gui-benchmark-drawings",
        runner="python",
    ),
    "gallery-assets": ProductScript(
        "tools/products/gallery.mjs", "target/gallery-assets", ("assets",)
    ),
    "gallery": ProductScript(
        "tools/products/gallery.mjs", "target/gallery-build", ("application",)
    ),
    "gallery-site": ProductScript(
        "tools/products/gallery.mjs", "target/gallery-site", ("site",)
    ),
    "gallery-fixtures": ProductScript(
        "tools/products/gallery.mjs", "target/gallery-fixtures", ("fixtures",)
    ),
    "react-fixtures": ProductScript(
        "tools/products/react-fixtures.mjs", "target/react-build"
    ),
    "canvas-fixtures": ProductScript(
        "tools/products/canvas-fixtures.mjs", "target/canvas-build"
    ),
    "textures": ProductScript("tools/products/textures.mjs", "target/texture-build"),
    "shapes": ProductScript("tools/products/shapes.mjs", "target/shapes-build"),
    "font-assets": ProductScript(
        "tools/assets/font_assets.py", "target/font-assets", runner="python"
    ),
    "surface-assets": ProductScript(
        "tools/assets/surface_assets.py", "target/surface-assets", runner="python"
    ),
    "terminal": ProductScript("tools/products/terminal.mjs", "target/terminal-build"),
    "surface-fixtures": ProductScript(
        "tools/products/surface-fixtures.mjs", "target/surface-build"
    ),
    "surface-gui-fixtures": ProductScript(
        "tools/products/surface-gui-fixtures.mjs", "target/surface-gui-build"
    ),
    "shared-host": ProductScript("tools/shared-host/build.mjs", "target/shared-host"),
    "mesh-pose-fixtures": ProductScript(
        "tools/products/mesh-pose-fixtures.mjs", "target/mesh-pose-build"
    ),
    "blender-viewer": ProductScript(
        "tools/products/blender-viewer.mjs", "target/blender-viewer"
    ),
    "blender-viewer-instrumentation": ProductScript(
        "tools/products/blender-viewer.mjs",
        "target/blender-viewer-instrumentation",
        ("render-instrumentation",),
    ),
    "blender-fixtures": ProductScript(
        "tools/products/blender-fixtures.mjs", "target/blender-test"
    ),
    "blender-headless-fixtures": ProductScript(
        "tools/products/blender-headless-fixtures.mjs", "target/blender-headless"
    ),
}


def catalog(egl_directory: str | None = None) -> dict[str, Task]:
    tasks: dict[str, Task] = {}

    def add(task: Task) -> None:
        if task.id in tasks:
            raise ValueError(f"Duplicate task: {task.id}")
        tasks[task.id] = task

    def build(
        name: str,
        dependencies: tuple[str, ...],
        outputs: tuple[str, ...],
        requirements: tuple[str, ...] = ("node", "npm", "rust"),
        source_roots: tuple[str, ...] = (),
    ) -> None:
        # The scheduler runs "rust" steps one at a time; builds without Cargo omit it.
        add(
            Task(
                f"build:{name}",
                f"Prepare {name}",
                operation("build", name),
                tuple(f"build:{d}" for d in dependencies),
                requirements,
                outputs,
                source_roots=source_roots,
            )
        )

    build(
        "cef-engine",
        (),
        ("target/cef-engine",),
        (),
        (
            "crates/ipp-server/cef/",
            "tools/pipeline/cef.py",
            "tools/pipeline/cef_engine.py",
        ),
    )
    build(
        "cef-demo-pages",
        (),
        ("target/cef-demo-pages",),
        ("node", "npm"),
        (
            "examples/demos/scenes/cockpit/browser-pages/",
            "tools/products/cef-demo-pages.mjs",
        ),
    )
    # Root files (including manifests, lockfiles and tsconfig) always participate.
    # Runtime builds also read renderer bridges and shaders under crates/.
    client_sources = ("packages/ipp-client/", "tools/")
    runtime_sources = (*client_sources, "crates/", "assets/", ".cargo/")
    # Gallery and Blender products read authoring sources, client code, bundled
    # resources and notices. Test-only edits should not repeat scene exports.
    application_sources = (
        "tools/",
        "packages/",
        "integrations/",
        "examples/",
        "assets/",
        "licences/",
        "crates/",
        ".cargo/",
    )
    build(
        "client",
        (),
        ("packages/ipp-client/dist",),
        ("node", "npm"),
        source_roots=client_sources,
    )
    build(
        "protocol-client-tools",
        (),
        ("target/protocol-client-tools",),
        ("rust",),
        source_roots=runtime_sources,
    )
    add(
        Task(
            "build:presentation-wire-host",
            "Compile the pinned Rust Host cancellation conformance driver",
            (
                node(),
                "crates/ipp-protocol/tests/presentation-cancellation.mjs",
                "--build",
            ),
            requirements=("node", "npm", "rust"),
            outputs=("target/presentation-wire-host",),
        )
    )
    add(
        Task(
            "build:cef-surface-prototype",
            "Build the isolated pinned Chromium/GLES experiment",
            (sys.executable, "tests/rendering/cef/run.py", "--build"),
            requirements=("rust",),
            outputs=("target/cef-prototype/debug/ipp-cef-surface-prototype",),
            source_roots=(
                "tests/rendering/cef/",
                "tools/pipeline/cef.py",
                "crates/ipp-render-gl/",
                "crates/ipp-render-scene/",
                "crates/ipp-core/",
                "tools/ipp-schema-derive/",
                ".cargo/",
            ),
        )
    )
    build(
        "native",
        (),
        (
            "target/integration-artifacts/native",
            "target/integration-artifacts/client",
            "target/integration-artifacts/native.contract",
        ),
        source_roots=runtime_sources,
    )
    # Target-specific GUI contract declarations resolve the root project's aliases.
    build(
        "typescript",
        ("native", "client", "react-gui-authoring", "gui-stress-fixtures"),
        ("dist",),
        ("node", "npm"),
    )
    build("headless-client", ("native",), ("target/headless-client",), ("node", "npm"))
    build(
        "asset-rejection-tests",
        ("native", "client"),
        ("target/asset-rejection-tests",),
        ("node", "npm"),
    )
    build(
        "react",
        ("client",),
        ("packages/ipp-react/dist",),
        ("node", "npm"),
        source_roots=("tools/", "packages/"),
    )
    build(
        "asset-rejection-worker-tests",
        ("native", "client"),
        ("target/asset-rejection-worker-tests",),
        ("node", "npm"),
    )
    build(
        "react-gui-authoring",
        ("react", "native"),
        ("target/react-gui-authoring", "target/react-gui-contract"),
        ("node", "npm"),
    )
    build(
        "react-attached",
        ("react", "native"),
        ("target/react-attached",),
        ("node", "npm"),
    )
    build(
        "world-hosts",
        (),
        ("target/world-host-build",),
        ("node", "npm", "rust", "wasm"),
        source_roots=runtime_sources,
    )
    build("dataset-fixtures", ("native",), ("target/datasets",), ("node", "npm"))
    build("plots-fixtures", ("native", "react"), ("target/plots",), ("node", "npm"))
    build(
        "scaling-host",
        (),
        ("target/scaling-host-build",),
        source_roots=runtime_sources,
    )
    build(
        "transport-fixtures", ("native",), ("target/multiplex-tests",), ("node", "npm")
    )
    build(
        "composed-query-fixtures",
        ("native",),
        ("target/composed-queries",),
        ("node", "npm"),
    )
    build("gui-motion-fixtures", (), ("target/gui-motion",), ("node", "npm"))
    build("gui-agents-fixtures", (), ("target/gui-agents",), ("node", "npm"))
    # The harness's Node side is typed by the native build's generated client.
    build(
        "gui-composites-fixtures",
        ("native",),
        ("target/gui-composites",),
        ("node", "npm"),
    )
    # The skin lab's tokens are typed by the generated contract declarations.
    build(
        "gui-default-skin-fixtures",
        ("react-gui-authoring",),
        ("target/gui-default-skin",),
        ("node", "npm"),
    )
    build(
        "gui-glass-skin-fixtures",
        ("react-gui-authoring",),
        ("target/gui-glass-skin",),
        ("node", "npm"),
    )
    build(
        "gui-stress-fixtures",
        ("react", "native"),
        ("target/gui-stress", "target/gui-stress-contract"),
        ("node", "npm"),
    )
    build(
        "worker-profiling-fixture",
        ("gallery", "gallery-fixtures", "browser:render-instrumentation"),
        ("target/worker-profiling",),
        ("node", "npm"),
    )
    build(
        "builtin-exporter",
        (),
        ("target/builtin-exporter",),
        ("rust",),
        source_roots=runtime_sources,
    )
    build("render-fixtures", (), ("target/render-fixtures",), ("node", "npm"))
    build("html-canvas-fixtures", ("native",), ("target/html-canvas",), ("node", "npm"))
    for name in PROFILES["browser"]:
        build(
            f"browser:{name}",
            ("client",),
            (f"target/browser-build/{name}",),
            ("node", "npm", "rust", "wasm"),
            source_roots=runtime_sources,
        )
    build(
        "lifecycle-probes",
        (),
        ("target/browser-build/lifecycle-probes.js",),
        ("node", "npm"),
    )
    build(
        "gui-benchmark-drawings",
        (),
        ("target/gui-benchmark-drawings",),
        ("python-tools",),
        source_roots=(
            "tools/assets/gui_benchmark_drawings.py",
            "tools/assets/convert_surface_asset.py",
            "tests/performance/fixtures/waveform.svg",
        ),
    )
    build(
        "gallery-assets",
        ("builtin-exporter",),
        ("target/gallery-assets",),
        ("node", "npm"),
        source_roots=application_sources,
    )
    build(
        "gallery",
        (
            "browser:render",
            "browser:webgpu",
            "react",
            "font-assets",
            "gallery-assets",
            "terminal",
        ),
        ("target/gallery-build",),
        ("node", "npm"),
        source_roots=application_sources,
    )
    build(
        "gallery-site",
        ("gallery",),
        ("target/gallery-site",),
        ("node", "npm"),
        source_roots=application_sources,
    )
    build(
        "gallery-fixtures",
        ("browser:render", "react", "gallery-assets", "browser:headless"),
        ("target/gallery-fixtures",),
        ("node", "npm"),
    )
    build("react-fixtures", ("react",), ("target/react-build",), ("node", "npm"))
    build(
        "canvas-fixtures",
        ("react", "native"),
        ("target/canvas-build",),
        ("node", "npm"),
    )
    build(
        "textures",
        ("react", "builtin-exporter"),
        ("target/texture-build",),
        ("node", "npm"),
    )
    build(
        "shapes",
        ("react", "builtin-exporter"),
        ("target/shapes-build",),
        ("node", "npm"),
    )
    build(
        "font-assets",
        (),
        ("target/font-assets", "target/font-sources"),
        ("python-tools",),
        source_roots=("tools/", "assets/fonts/"),
    )
    build(
        "surface-assets",
        ("font-assets",),
        ("target/surface-assets",),
        ("python-tools",),
        source_roots=("tools/", "assets/fonts/", "examples/surface-terminal/"),
    )
    build(
        "terminal",
        ("browser:render", "font-assets"),
        ("target/terminal-build",),
        ("node", "npm"),
    )
    build(
        "surface-fixtures",
        ("react", "native", "surface-assets"),
        ("target/surface-build",),
        ("node", "npm"),
    )
    build(
        "surface-gui-fixtures",
        ("surface-fixtures",),
        ("target/surface-gui-build",),
        ("node", "npm"),
    )
    for name in ("gles-host", "gles-host-instrumentation"):
        build(name, (), (f"target/{name}",), ("node", "npm", "rust"), runtime_sources)
    for name in (
        "metal-host",
        "metal-host-instrumentation",
        "webgpu-host",
        "webgpu-host-instrumentation",
    ):
        add(
            Task(
                f"build:{name}",
                f"Build the offscreen {name} and generated client",
                operation("build", name),
                requirements=("node", "npm", "rust"),
                outputs=(f"target/{name}",),
                source_roots=runtime_sources,
                platforms=("darwin",),
            )
        )
    # The shared development Host command; `host start` builds gles-host itself.
    build(
        "shared-host",
        (),
        ("target/shared-host",),
        ("node", "npm"),
        source_roots=application_sources,
    )
    build("mesh-pose-fixtures", (), ("target/mesh-pose-build",), ("node", "npm"))
    build(
        "skinning-fixtures",
        ("builtin-exporter",),
        ("target/skinning-build",),
        ("rust",),
        source_roots=runtime_sources,
    )
    build(
        "blender-viewer",
        ("browser:render", "react"),
        ("target/blender-viewer",),
        ("node", "npm"),
        source_roots=application_sources,
    )
    # Test-only: the same viewer on the instrumentation runtime, for scenarios
    # that simulate context loss.
    build(
        "blender-viewer-instrumentation",
        ("browser:render-instrumentation", "react"),
        ("target/blender-viewer-instrumentation",),
        ("node", "npm"),
        source_roots=application_sources,
    )
    build(
        "blender-fixtures",
        ("react", "native"),
        ("target/blender-test",),
        ("node", "npm"),
    )
    # Its typecheck reads the native generated client.
    build(
        "blender-headless-fixtures",
        ("native",),
        (
            "target/blender-headless/scenario.js",
            "target/blender-headless/blender-headless.test.js",
            "target/blender-headless/blender-disk-headless.test.js",
        ),
        ("node", "npm"),
    )
    build(
        "blender-addon",
        (),
        (blender_addon.archive_path().relative_to(ROOT).as_posix(),),
        ("blender-wheels",),
        source_roots=("tools/", "integrations/blender/"),
    )

    def check(
        name: str,
        command: tuple[str, ...],
        requirements: tuple[str, ...] = (),
        dependencies: tuple[str, ...] = (),
        platforms: tuple[str, ...] = (),
    ) -> None:
        add(
            Task(
                f"check:{name}",
                f"Check {name}",
                command,
                dependencies,
                requirements,
                platforms=platforms,
            )
        )

    add(
        Task(
            "check:distribution-sizes",
            "Measure current browser distributions without size ceilings",
            (
                *operation("measure"),
                *(
                    value
                    for profile in PROFILES["browser"]
                    for value in ("--profile", profile)
                ),
                "--output",
                "target/measurements/distribution-sizes.json",
            ),
            tuple(f"build:browser:{name}" for name in PROFILES["browser"]),
            ("rust", "node", "git"),
            ("target/measurements/distribution-sizes.json",),
        )
    )
    check("repository", (sys.executable, "tools/check_repo.py"), ("git",))
    check("catalog", operation("catalog"))
    check("workspace", (sys.executable, "tools/check_workspace.py"), ("rust",))
    check("diff", ("git", "diff", "--check", "HEAD"), ("git",))
    check(
        "typecheck",
        (node(), "node_modules/typescript/bin/tsc", "--noEmit"),
        ("node", "npm"),
        (
            "build:native",
            "build:client",
            "build:react-gui-authoring",
            "build:gui-stress-fixtures",
        ),
    )
    check("python-types", operation("python-types"), ("python-tools",))
    for language, requirements in {
        "js": ("git", "node", "npm"),
        "python": ("git", "python-tools"),
        "rust": ("rust",),
        "md": ("git", "node", "npm"),
    }.items():
        check(
            f"format-{language}", operation("format", language, "check"), requirements
        )
    check(
        "cef-format",
        (
            "cargo",
            "fmt",
            "--manifest-path",
            "tests/rendering/cef/Cargo.toml",
            "--",
            "--check",
        ),
        ("rust",),
        platforms=("linux",),
    )
    check(
        "cef-clippy",
        (sys.executable, "tests/rendering/cef/run.py", "--clippy"),
        ("rust",),
        platforms=("linux",),
    )
    check(
        "cef-cache",
        (
            sys.executable,
            "-m",
            "unittest",
            "discover",
            "-s",
            "tools/tests",
            "-p",
            "test_cef.py",
        ),
    )
    # Production is the workspace default; all-features adds every instrumentation
    # axis, the WASM renderer and core's test-only oracle.
    for name, flags in (("default", ()), ("all-features", ("--all-features",))):
        check(
            f"clippy-{name}",
            (
                "cargo",
                "clippy",
                "--workspace",
                "--all-targets",
                *flags,
                "--locked",
                "--",
                "-D",
                "warnings",
            ),
            ("rust",),
        )
        check(
            f"wasm-{name}",
            (
                "cargo",
                "build",
                "-p",
                "ipp-wasm",
                "--target",
                "wasm32-unknown-unknown",
                *flags,
                "--locked",
            ),
            ("rust", "wasm"),
        )
    # One contract per host target; both come from the same compiled schema.
    check("contracts", operation("contracts"), ("node", "npm", "rust", "wasm"))
    check(
        "browser-identities",
        operation("browser-identities"),
        (),
        (
            "check:contracts",
            *(f"build:browser:{name}" for name in PROFILES["browser"]),
        ),
    )
    check(
        "contract-identities",
        operation("contract-identities"),
        ("rust",),
        ("check:contracts",),
    )

    for name, suite in SUITES.items():
        for entry in suite.get("commands", []):
            replacements = {
                "@python": sys.executable,
                "@development-python": development_python(),
                "@node": node(),
                "@blender": blender(),
            }
            if egl_directory:
                replacements["@egl"] = egl_directory
            command = tuple(replacements.get(part, part) for part in entry["command"])
            add(
                Task(
                    f"test:{name}:{entry['name']}",
                    suite["description"],
                    command,
                    tuple(f"build:{b}" for b in entry["builds"]),
                    tuple(entry["requirements"]),
                    platforms=tuple(entry.get("platforms", ())),
                )
            )
        for file in suite.get("files", []):
            id_ = f"test:{file}"
            inputs = TEST_INPUTS[file]
            tasks[id_] = Task(
                id_,
                f"Run {file}",
                (node(), "--test", "--test-concurrency=1", file),
                tuple(f"build:{b}" for b in inputs["builds"]),
                tuple(inputs["requirements"]),
            )

    for record in GLES_CHECKS:
        replacements = {"@node": node()}
        if egl_directory:
            replacements["@egl"] = egl_directory
        add(
            Task(
                record["id"],
                f"Native GLES {record['id'].removeprefix('check:gles-')}",
                tuple(replacements.get(part, part) for part in record["command"]),
                tuple(record["dependencies"]),
                # Cargo examples need Rust; checks driving a generated client
                # through prepared hosts declare their own requirements instead.
                (
                    *(("rust",) if record["command"][0] == "cargo" else ()),
                    "gles",
                    *record.get("requirements", []),
                ),
            )
        )
    from .trace import register as register_traces

    register_traces(tasks)
    select(tasks, [])
    from .benchmark import register

    register(tasks)
    return tasks


def suite_ids(names: list[str]) -> list[str]:
    result: list[str] = []
    for name in names:
        if name not in SUITES:
            raise ValueError(f"Unknown suite: {name}. Use test --list.")
        if name == "contracts":
            result.extend(("check:contracts", "check:contract-identities"))
        result.extend(
            f"test:{name}:{entry['name']}" for entry in SUITES[name].get("commands", [])
        )
        result.extend(f"test:{file}" for file in SUITES[name].get("files", []))
    return list(dict.fromkeys(result))


def regression_ids(tasks: dict[str, Task], *, full: bool = False) -> list[str]:
    if full:
        return [
            name
            for name, task in tasks.items()
            if name.startswith(("check:", "test:"))
            and (not task.platforms or sys.platform in task.platforms)
        ]
    return [
        "check:repository",
        "check:catalog",
        "check:diff",
        *[f"check:format-{name}" for name in ("js", "python", "rust", "md")],
        "check:python-types",
        "check:workspace",
        "check:typecheck",
        *suite_ids(["runner"]),
        "check:clippy-default",
        "test:rust:default",
        *suite_ids(["client", "native"]),
    ]


def regression_group_ids(names: list[str]) -> list[str]:
    result: list[str] = []
    for name in names:
        if name not in REGRESSION_GROUPS:
            raise ValueError(
                f"Unknown regression group: {name}. Use regression --list."
            )
        group = REGRESSION_GROUPS[name]
        result.extend(suite_ids(list(group.suites)))
        result.extend(group.steps)
    tasks = catalog()
    return [
        name
        for name in dict.fromkeys(result)
        if not tasks[name].platforms or sys.platform in tasks[name].platforms
    ]
