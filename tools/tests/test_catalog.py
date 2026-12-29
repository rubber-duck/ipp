"""Catalog and registry structure, CI wiring, and suite and task validation."""

from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))

from pipeline import product_reads
from pipeline.catalog import (
    REGRESSION_GROUPS,
    catalog,
    regression_group_ids,
    regression_ids,
    suite_ids,
)
from pipeline.catalog_validation import validate_catalog
from pipeline.model import ROOT, Task, select
from pipeline.registries import GLES_CHECKS, SUITES, TEST_INPUTS
from pipeline.selection import affected
from support import plan


class CatalogTests(unittest.TestCase):
    def test_gallery_ci_only_builds_and_deploys_the_artifact(self):
        # Job blocks at two-space indentation below `jobs:`; no YAML dependency.
        jobs: dict[str, list[str]] = {}
        current = None
        lines = (ROOT / ".github/workflows/gallery-pages.yml").read_text()
        for line in lines.split("jobs:\n", 1)[1].splitlines():
            if line.startswith("  ") and not line.startswith("   "):
                current = line.strip().removesuffix(":")
                jobs[current] = []
            elif current:
                jobs[current].append(line.strip())
        self.assertEqual(set(jobs), {"build", "deploy"})
        build = jobs["build"]
        self.assertNotIn("python tools/ipp.py setup blender", build)
        self.assertTrue(any(line.startswith("timeout-minutes: ") for line in build))
        for step in (
            "run: python tools/ipp.py build gallery-site",
            "~/.cargo/registry/cache/",
            "target/wasm32-unknown-unknown/",
            "path: target/gallery-site",
            "path: target/pipeline/runs/",
        ):
            self.assertIn(step, build)
        self.assertTrue(any(line.startswith("uses: actions/cache@") for line in build))
        self.assertFalse(
            any(
                "tools/ipp.py test " in line or "tools/ipp.py regression" in line
                for line in build
            )
        )
        self.assertIn("needs: build", jobs["deploy"])

    def test_every_suite_and_full_selection_resolves(self):
        validate_catalog()
        tasks = catalog("/example/egl")
        full = select(tasks, regression_ids(tasks, full=True))
        self.assertEqual(len(full), len({task.id for task in full}))
        ids = [task.id for task in full]
        for name in SUITES:
            applicable = {
                id_
                for id_ in suite_ids([name])
                if not tasks[id_].platforms or sys.platform in tasks[id_].platforms
            }
            self.assertTrue(applicable.issubset(ids))
        self.assertIn("check:gles-particles", ids)
        self.assertIn("check:browser-identities", ids)
        self.assertIn("check:contracts", ids)
        self.assertIn("check:contract-identities", ids)

    def test_mapped_rust_test_targets_run_in_their_suites(self):
        # Selecting a suite for a Cargo test target is only useful when one of
        # its commands runs that target.
        targets = {
            "gui": ["schema_rows"],
            "skinning": ["skeleton", "skeleton_animation"],
            "snapshots": ["world_persistence"],
        }
        for suite, names in targets.items():
            commands = [entry["command"] for entry in SUITES[suite]["commands"]]
            for name in names:
                with self.subTest(suite=suite, target=name):
                    self.assertTrue(
                        any(
                            command[:3] == ["cargo", "test", "-p"]
                            and "ipp-core" in command
                            and any(
                                command[i : i + 2] == ["--test", name]
                                for i in range(len(command) - 1)
                            )
                            for command in commands
                        )
                    )

    def test_publication_gles_roots_and_plans_preserve_target_requirements(self):
        for record in GLES_CHECKS:
            if not record["id"].startswith("check:gles-publications"):
                continue
            with self.subTest(check=record["id"]):
                for source in record["sourceRoots"]:
                    path = ROOT / source
                    self.assertTrue(path.exists(), source)
                    self.assertEqual(path.is_dir(), source.endswith("/"), source)
                selected = plan(
                    "regression", "--only", record["id"], "--egl-dir", "/validation/egl"
                )
                consumer = selected.tasks[-1]
                self.assertEqual(consumer.id, record["id"])
                self.assertEqual(
                    consumer.command,
                    tuple(
                        "/validation/egl" if argument == "@egl" else argument
                        for argument in record["command"]
                    ),
                )
                self.assertEqual(consumer.dependencies, tuple(record["dependencies"]))
                self.assertTrue({"rust", "gles"}.issubset(consumer.requirements))
                self.assertIn(
                    "build:surface-assets", [task.id for task in selected.tasks]
                )

    def test_native_retained_gui_check_drives_its_client_on_the_selected_egl(self):
        task = catalog("/validation/egl")["check:gles-retained-gui"]
        self.assertEqual(
            task.command[1:],
            ("target/surface-gui-build/retained-gui.native.test.js", "/validation/egl"),
        )
        self.assertTrue({"gles", "node", "browser"}.issubset(task.requirements))
        # Its hosts are prebuilt, so it never holds the scheduler's Cargo slot.
        self.assertNotIn("rust", task.requirements)
        self.assertIn("build:gles-host-instrumentation", task.dependencies)
        ids, _ = affected(["crates/ipp-server/src/presentation/channel.rs"], [])
        self.assertEqual(
            [id_ for id_ in ids if id_.startswith("check:gles-")],
            ["check:gles-retained-gui"],
        )

    def test_cef_selection_is_narrow_and_full_group_includes_its_checks(self):
        ids, _ = affected(["crates/ipp-render-gl/src/lib.rs"], ["surfaces"])
        self.assertNotIn("test:cef-surface:native", ids)
        for path in (
            "tests/rendering/cef/driver.rs",
            "crates/ipp-render-gl/src/services/render/device/gles/dma_buf/copy.rs",
            "crates/ipp-render-gl/src/services/render/device/gles/external_image/copy.frag",
            "crates/ipp-render-gl/src/services/render/device/gles/completion_fences.rs",
            "crates/ipp-render-gl/src/services/render/shaders/surface_bitmap.vert",
            "crates/ipp-render-gl/src/services/render/shaders/surface_bitmap.frag",
            "crates/ipp-render-gl/src/services/render/shaders/surface-intersection-vertex.glsl",
            "crates/ipp-render-gl/src/services/render/shaders/surface-intersection-fragment.glsl",
            "crates/ipp-render-gl/examples/smoke/egl.rs",
        ):
            with self.subTest(path=path):
                ids, _ = affected([path], [])
                self.assertIn("test:cef-surface:native", ids)
        expected = {
            "test:cef-surface:native",
            "check:cef-format",
            "check:cef-clippy",
            "check:cef-cache",
        }
        group_expected = (
            {"test:native-cef:macos", "test:metal-browser:macos", "check:cef-cache"}
            if sys.platform == "darwin"
            else expected
        )
        self.assertTrue(group_expected.issubset(regression_group_ids(["cef"])))
        self.assertTrue(group_expected.issubset(regression_ids(catalog(), full=True)))

    def test_webkit_input_reads_the_driver_source_without_requiring_dist(self):
        entry = ROOT / "tests/rendering/metal-webkit-input.test.mjs"
        self.assertEqual(
            product_reads.imported(
                entry, "../../dist/tests/rendering/drivers/native-cef.js"
            ),
            ROOT / "tests/rendering/drivers/native-cef.ts",
        )

    def test_native_cef_and_linux_prototype_select_their_own_platform(self):
        for platform, included, excluded in (
            ("darwin", "test:native-cef:macos", "test:cef-surface:native"),
            ("linux", "test:cef-surface:native", "test:native-cef:macos"),
        ):
            with self.subTest(platform=platform), patch("sys.platform", platform):
                full = regression_ids(catalog(), full=True)
                group = regression_group_ids(["cef"])
                self.assertIn(included, full)
                self.assertIn(included, group)
                self.assertNotIn(excluded, full)
                self.assertNotIn(excluded, group)

    def test_catalog_rejects_invalid_gles_source_roots(self):
        for root in ("../outside.rs", "crates/ipp-render-gl/examples/missing.rs"):
            with (
                self.subTest(root=root),
                patch.dict(GLES_CHECKS[0], sourceRoots=[root]),
            ):
                with self.assertRaisesRegex(ValueError, "invalid source root"):
                    validate_catalog()

    def test_catalog_rejects_missing_or_escaping_source_roots(self):
        for root in (
            "../outside/",
            "tests",
            "missing-directory/",
            "tests/rendering/pages/missing.tsx",
            "tools/ipp.py/",
            "../tools/ipp.py",
        ):
            with (
                self.subTest(root=root),
                patch.dict(SUITES["blender"], sourceRoots=[root]),
            ):
                with self.assertRaisesRegex(ValueError, "invalid source root"):
                    validate_catalog()

    def test_catalog_rejects_undeclared_product_reads(self):
        root = "dist/tests/react/gui-authoring/gui-root.test.js"
        with patch.dict(TEST_INPUTS[root], builds=["typescript"]):
            with self.assertRaisesRegex(
                ValueError,
                f"test:{root} reads target/browser-build/render .* "
                "without build:browser:render",
            ):
                validate_catalog()

    def test_catalog_rejects_partition_exclusions_nothing_names(self):
        entry = next(
            entry
            for entry in SUITES["presentation"]["commands"]
            if entry["name"] == "webgl"
        )
        with patch.dict(
            entry, partitionExcludes=[*entry["partitionExcludes"], "target/gui-motion"]
        ):
            with self.assertRaisesRegex(
                ValueError, "excludes target/gui-motion, which it never names"
            ):
                validate_catalog()

    def test_shared_imports_are_read_once_per_validation_and_rechecked_after_edits(
        self,
    ):
        tasks = {
            "build:asset": Task(
                "build:asset", "asset", ("build",), outputs=("target/asset",)
            ),
            "test:a": Task("test:a", "a", ("node", "tests/a.ts"), ("build:asset",)),
            "test:b": Task("test:b", "b", ("node", "tests/b.ts")),
        }
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            tests = root / "tests"
            tests.mkdir()
            for entry in ("a.ts", "b.ts"):
                (tests / entry).write_text('import "./shared.js";')
            shared = tests / "shared.ts"
            shared.write_text('import "./a.js"; const path = "target/asset/file";')
            with (
                patch.object(product_reads, "ROOT", root),
                patch.object(
                    product_reads, "module_reads", wraps=product_reads.module_reads
                ) as read,
            ):
                self.assertEqual(
                    product_reads.undeclared_product_reads(tasks, {}),
                    [
                        "test:b reads target/asset/file (tests/shared.ts) without build:asset"
                    ],
                )
                self.assertEqual(read.call_count, 3)
                shared.write_text('import "./a.js";')
                self.assertEqual(product_reads.undeclared_product_reads(tasks, {}), [])

    def test_groups_keep_all_full_checks_reachable_and_benchmarks_separate(self):
        tasks = catalog("/example/egl")
        grouped = regression_group_ids(list(REGRESSION_GROUPS))
        covered = set(regression_ids(tasks)) | set(grouped)
        self.assertEqual(covered, set(regression_ids(tasks, full=True)))
        for group in REGRESSION_GROUPS:
            with self.subTest(group=group):
                selected = plan("regression", "--group", group)
                self.assertFalse(
                    any(task.id.startswith("benchmark:") for task in selected.tasks)
                )
        selected = plan("regression", "--group", "gles")
        self.assertTrue(any("gles" in task.requirements for task in selected.tasks))

    def test_new_checks_need_an_on_demand_group_or_core_assignment(self):
        tasks = catalog()
        tasks["check:new"] = Task(
            "check:new", "New check", (sys.executable, "-c", "pass")
        )
        with patch("pipeline.catalog_validation.catalog", return_value=tasks):
            with self.assertRaisesRegex(ValueError, "Assign checks/suites.*check:new"):
                validate_catalog()

    def test_unknown_steps_cycles_and_invalid_outputs_fail_before_execution(self):
        with self.assertRaisesRegex(ValueError, "Unknown task"):
            plan("regression", "--only", "check:native-default")
        with self.assertRaisesRegex(ValueError, "Unknown suite"):
            plan("test", "camera")
        with self.assertRaisesRegex(ValueError, "Name focused suites"):
            plan("test")
        command = (sys.executable, "-c", "pass")
        with self.assertRaisesRegex(ValueError, "cycle"):
            select(
                {
                    "a": Task("a", "a", command, ("b",)),
                    "b": Task("b", "b", command, ("a",)),
                },
                ["a"],
            )
        with self.assertRaisesRegex(ValueError, "within the workspace"):
            Task("a", "a", command, outputs=("../outside",))

    def test_product_overlap_is_checked_across_the_whole_catalog(self):
        def products(first, second):
            return {
                "a": Task("a", "a", ("build",), outputs=(first,)),
                "b": Task("b", "b", ("build",), outputs=(second,)),
            }

        for first, second in (
            ("target/shared", "target/shared/child"),
            ("target/shared/subdir/child", "target/shared"),
            ("target/shared", "target/./shared"),
        ):
            with self.subTest(first=first, second=second):
                with self.assertRaisesRegex(ValueError, "Overlapping products"):
                    select(products(first, second), ["a"])
        siblings = products("target/shared", "target/shared-other")
        self.assertEqual(select(siblings, ["a"]), (siblings["a"],))


if __name__ == "__main__":
    unittest.main()
