"""Concurrent step scheduling and browser device ownership."""

from contextlib import redirect_stderr
from functools import cache
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from pipeline.artifacts import source_identity
from pipeline.cli import main, make_plan, parser
from pipeline.environment import Requirement, probe
from pipeline.model import ROOT, Plan, Task
from pipeline.runner import (
    device_environment,
    retry_ids,
    run_plan,
    scheduler_widths,
)

# Measure real subprocess intervals. Where overlap matters, a child waits for
# its peer to start. Others wait for the runner to publish a specific outcome.
OBSERVE_STEP = """
import json, os, sys, time
from pathlib import Path

name, peer, until = json.loads(sys.argv[1])
start = time.monotonic_ns()
summary = Path(os.environ["IPP_PIPELINE_RUN"]) / "summary.json"
output = Path("target") / name
output.with_suffix(".ready").touch()
while peer and not (Path("target") / peer).with_suffix(".ready").exists():
    time.sleep(0.005)
while True:
    steps = json.loads(summary.read_text())["steps"]
    states = {step["id"]: step["status"] for step in steps}
    if states[name] == "running" and (not until or states[until[0]] == until[1]):
        break
    time.sleep(0.005)
output.write_text(json.dumps({"interval": [start, time.monotonic_ns()], "states": states}))
"""


class Fixture(unittest.TestCase):
    """A temporary checkout with helpers; holds no tests of its own."""

    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory(prefix="ipp-scheduler-test-")
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        subprocess.run(["git", "init", "-q"], cwd=self.root, check=True)
        (self.root / ".gitignore").write_text("target/\n")
        subprocess.run(["git", "add", ".gitignore"], cwd=self.root, check=True)
        subprocess.run(
            [
                "git",
                "-c",
                "user.name=Pipeline test",
                "-c",
                "user.email=pipeline@example.invalid",
                "commit",
                "-qm",
                "Test fixture",
            ],
            cwd=self.root,
            check=True,
        )

    def command(self, id_, source, dependencies=(), **options):
        return Task(id_, id_, (sys.executable, "-c", source), dependencies, **options)

    def observe(self, id_, dependencies=(), *, peer=None, until=None, **options):
        command = (sys.executable, "-c", OBSERVE_STEP, json.dumps([id_, peer, until]))
        return Task(id_, id_, command, dependencies, timeout=10, **options)

    def observation(self, id_):
        return json.loads((self.root / "target" / id_).read_text())

    def interval(self, id_):
        return self.observation(id_)["interval"]

    def overlap(self, first, second):
        a, b = self.interval(first), self.interval(second)
        return a[0] < b[1] and b[0] < a[1]

    def run_tasks(self, tasks, **options):
        selected = Plan("test", tuple(task.id for task in tasks), tuple(tasks))
        with redirect_stderr(io.StringIO()):
            return run_plan(selected, root=self.root, preflight=False, **options)

    def device_task(self, id_="device", requirements=()):
        source = f"import os,pathlib; pathlib.Path('{id_}').write_text(repr(os.environ.get('IPP_BROWSER_ANGLE')))"
        return self.command(id_, source, requirements=requirements)

    def seen(self, id_="device"):
        return eval((self.root / id_).read_text())


class SchedulerTests(Fixture):
    def test_widths_come_from_the_machine_and_are_recorded(self):
        report = self.run_tasks([self.command("ok", "pass")])
        cores = os.process_cpu_count() or 1
        self.assertEqual(report["scheduler"]["availableCores"], cores)
        self.assertEqual(report["scheduler"]["steps"], scheduler_widths()["steps"])
        self.assertGreaterEqual(report["scheduler"]["browser"], 1)
        self.assertEqual(report["scheduler"]["cargo"], 1)
        saved = json.loads((Path(report["directory"]) / "summary.json").read_text())
        self.assertEqual(saved["scheduler"], report["scheduler"])
        self.assertEqual(saved["version"], 2)

    def test_browser_concurrency_is_bounded_and_leaves_capacity_for_other_steps(self):
        for cores, steps, browsers in [
            (1, 2, 1),
            (2, 2, 1),
            (4, 4, 2),
            (8, 8, 4),
            (9, 9, 5),
            (10, 11, 6),
            (12, 11, 6),
            (32, 17, 6),
        ]:
            with (
                self.subTest(cores=cores),
                patch("os.process_cpu_count", return_value=cores),
            ):
                widths = scheduler_widths()
                self.assertEqual(widths["steps"], steps)
                self.assertEqual(widths["browser"], browsers)
                self.assertGreater(widths["steps"], browsers)
                self.assertEqual(widths["cargo"], 1)
                self.assertEqual(scheduler_widths(serial=True)["browser"], 1)

    def test_live_runs_are_serial(self):
        report = self.run_tasks(
            [self.observe("one"), self.observe("two"), self.observe("three", ("two",))],
            live=True,
        )
        self.assertEqual(report["status"], "passed")
        self.assertTrue(report["scheduler"]["serial"])
        self.assertEqual(self.observation("one")["states"]["two"], "pending")
        self.assertFalse(self.overlap("one", "two"))

    def test_independent_steps_overlap_and_dependents_wait(self):
        tasks = [
            self.observe("slow", until=("quick", "passed")),
            self.observe("quick", peer="slow"),
            self.observe("after-slow", ("slow",)),
            self.observe("after-both", ("slow", "quick")),
        ]
        report = self.run_tasks(tasks)
        self.assertEqual(report["status"], "passed")
        self.assertTrue(self.overlap("slow", "quick"))
        for dependent, dependencies in (
            ("after-slow", ("slow",)),
            ("after-both", ("slow", "quick")),
        ):
            for dependency in dependencies:
                self.assertGreaterEqual(
                    self.interval(dependent)[0], self.interval(dependency)[1]
                )
        # Report order and log names follow the plan, not completion order.
        self.assertEqual(
            [step["id"] for step in report["steps"]], [t.id for t in tasks]
        )
        self.assertEqual(
            [Path(step["log"]).name[:3] for step in report["steps"]],
            ["001", "002", "003", "004"],
        )

    def test_cargo_steps_never_overlap(self):
        report = self.run_tasks(
            [
                self.observe("cargo-a", peer="node", requirements=("rust",)),
                self.observe("cargo-b", requirements=("rust", "wasm")),
                self.observe("node", peer="cargo-a", requirements=("node",)),
            ]
        )
        self.assertEqual(report["status"], "passed")
        self.assertEqual(self.observation("cargo-a")["states"]["cargo-b"], "pending")
        self.assertFalse(self.overlap("cargo-a", "cargo-b"))
        self.assertTrue(self.overlap("node", "cargo-a"))

    def test_prerequisite_gets_cargo_before_a_leaf_and_unlocks_parallel_work(self):
        tasks = [
            self.observe("suite", peer="client", requirements=("rust",)),
            self.observe("generator", requirements=("rust",)),
            self.observe("client", ("generator",), peer="suite"),
        ]
        report = self.run_tasks(tasks)
        self.assertEqual(report["status"], "passed")
        self.assertEqual(self.observation("generator")["states"]["suite"], "pending")
        self.assertEqual(self.observation("suite")["states"]["generator"], "passed")
        self.assertTrue(self.overlap("suite", "client"))
        self.assertEqual(
            [step["id"] for step in report["steps"]], [t.id for t in tasks]
        )

    def test_browser_steps_respect_the_browser_width(self):
        widths = {**scheduler_widths(), "steps": 4, "browser": 1}
        with patch("pipeline.runner.scheduler_widths", return_value=widths):
            report = self.run_tasks(
                [
                    self.observe("browser-a", peer="other", requirements=("browser",)),
                    self.observe("browser-b", requirements=("browser",)),
                    self.observe("other", peer="browser-a"),
                ]
            )
        self.assertEqual(report["status"], "passed")
        self.assertEqual(
            self.observation("browser-a")["states"]["browser-b"], "pending"
        )
        self.assertFalse(self.overlap("browser-a", "browser-b"))
        self.assertTrue(self.overlap("other", "browser-a"))

    def test_failures_block_dependents_while_independent_work_continues(self):
        tasks = [
            self.command("failure", "import sys; sys.exit(3)"),
            self.observe("independent", until=("failure", "failed")),
            self.command("blocked", "raise SystemExit('must not run')", ("failure",)),
            self.observe("after-independent", ("independent",)),
        ]
        report = self.run_tasks(tasks)
        self.assertEqual(
            [step["status"] for step in report["steps"]],
            ["failed", "passed", "blocked", "passed"],
        )
        self.assertEqual(report["steps"][2]["blockedBy"], ["failure"])
        retry, _ = retry_ids(Path(report["directory"]) / "summary.json", self.root)
        self.assertEqual(retry, ["failure", "blocked"])

    def test_fail_fast_stops_new_starts_and_lets_running_steps_finish(self):
        tasks = [
            self.command("timeout", "import time; time.sleep(60)", timeout=1),
            self.observe("running", until=("timeout", "failed")),
            self.command("blocked", "pass", ("timeout",)),
            self.command("later", "pass", ("running",)),
        ]
        report = self.run_tasks(tasks, fail_fast=True)
        statuses = [step["status"] for step in report["steps"]]
        self.assertEqual(statuses, ["failed", "passed", "blocked", "not_run"])
        self.assertTrue(report["steps"][0]["timedOut"])
        retry, _ = retry_ids(Path(report["directory"]) / "summary.json", self.root)
        self.assertEqual(retry, ["timeout", "blocked", "later"])

    def test_summary_stays_valid_json_while_steps_run(self):
        tasks = [self.observe(f"reader-{index}") for index in range(4)]
        report = self.run_tasks(tasks)
        self.assertEqual(report["status"], "passed")
        for task in tasks:
            self.assertEqual(self.observation(task.id)["states"][task.id], "running")

    @unittest.skipIf(
        os.name == "nt",
        "POSIX signal-handler fixture; Windows uses job/process-tree termination",
    )
    def test_cancellation_terminates_every_running_tree(self):
        descendant = "from pathlib import Path; import os,signal,sys,time; signal.signal(signal.SIGTERM, lambda *_: (Path(f'stopped-{sys.argv[1]}').touch(), os._exit(0))); Path(f'ready-{sys.argv[1]}').touch(); time.sleep(60)"
        # Reap the descendant after group termination. An exiting parent can
        # otherwise race the runner's final hard kill against the marker write.
        parent = f"""
import signal, subprocess, sys
signal.signal(signal.SIGTERM, lambda *_: None)
child = subprocess.Popen([sys.executable, "-c", {descendant!r}, "NAME"])
sys.exit(child.wait())
"""
        cancel = threading.Event()

        def stop_when_ready():
            deadline = time.monotonic() + 10
            while time.monotonic() < deadline and not all(
                (self.root / f"ready-{name}").exists() for name in ("a", "b")
            ):
                time.sleep(0.02)
            cancel.set()

        stopper = threading.Thread(target=stop_when_ready)
        stopper.start()
        try:
            report = self.run_tasks(
                [
                    self.command("a", parent.replace("NAME", "a")),
                    self.command("b", parent.replace("NAME", "b")),
                    self.command("later", "pass", ("a",)),
                ],
                cancel=cancel,
            )
        finally:
            cancel.set()
            stopper.join(timeout=11)
        for name in ("a", "b"):
            self.assertTrue((self.root / f"stopped-{name}").exists())
        self.assertEqual(
            [step["status"] for step in report["steps"]],
            ["cancelled", "cancelled", "cancelled"],
            [step.get("error") for step in report["steps"]],
        )
        self.assertEqual(report["status"], "cancelled")


class BrowserDeviceTests(Fixture):
    def test_software_removes_the_ambient_device_and_hardware_sets_it(self):
        with patch.dict(os.environ, {"IPP_BROWSER_ANGLE": "vulkan"}):
            for device, expected in (
                ("software", None),
                ("vulkan", "vulkan"),
                ("gl-egl", "gl-egl"),
                ("metal", "metal"),
            ):
                with self.subTest(device=device):
                    report = self.run_tasks([self.device_task()], browser_device=device)
                    self.assertEqual(self.seen(), expected)
                    self.assertEqual(report["browser"]["device"], device)
                    self.assertEqual(
                        report["environmentSelection"]["browserDevice"], device
                    )
                    (self.root / "device").unlink()

    def test_selected_egl_directory_reaches_every_child(self):
        source = "import os,pathlib; pathlib.Path('egl').write_text(repr(os.environ.get('IPP_EGL_LIBRARY_DIR')))"
        for ambient, selected, expected in (
            (None, "/selected/egl", "/selected/egl"),
            ("/ambient/egl", "/selected/egl", "/selected/egl"),
            (None, None, None),
        ):
            with self.subTest(ambient=ambient, selected=selected):
                with patch.dict(os.environ):
                    os.environ.pop("IPP_EGL_LIBRARY_DIR", None)
                    if ambient:
                        os.environ["IPP_EGL_LIBRARY_DIR"] = ambient
                    with patch("pipeline.runner.inspect", return_value=[]) as inspect:
                        task = self.command("egl", source, requirements=("gles",))
                        with redirect_stderr(io.StringIO()):
                            report = run_plan(
                                Plan("test", (task.id,), (task,)),
                                root=self.root,
                                egl_directory=selected,
                            )
                self.assertEqual(eval((self.root / "egl").read_text()), expected)
                self.assertEqual(
                    report["environmentSelection"].get("IPP_EGL_LIBRARY_DIR"), expected
                )
                # The preflight probes the same selection.
                self.assertEqual(
                    inspect.call_args.args[3].get("IPP_EGL_LIBRARY_DIR"), expected
                )

    def test_retry_passes_the_recorded_egl_directory_to_the_runner(self):
        report = self.root / "summary.json"
        report.write_text(
            json.dumps(
                {
                    "version": 2,
                    "root": str(ROOT),
                    "eglDirectory": "/recorded/egl",
                    "steps": [{"id": "check:catalog", "status": "failed"}],
                }
            )
        )
        for extra, expected in (([], "/recorded/egl"), (["--egl-dir", "/new"], "/new")):
            with self.subTest(extra=extra):
                with patch.dict(os.environ):
                    os.environ.pop("IPP_EGL_LIBRARY_DIR", None)
                    with (
                        patch(
                            "pipeline.cli.run_plan", return_value={"status": "passed"}
                        ) as runner,
                        redirect_stderr(io.StringIO()),
                    ):
                        self.assertEqual(main(["retry", str(report), *extra]), 0)
                self.assertEqual(runner.call_args.kwargs["egl_directory"], expected)

    def test_manifests_record_the_device(self):
        build = self.command(
            "build",
            "from pathlib import Path; Path('target/out').mkdir(parents=True); Path('target/out/file').touch()",
            outputs=("target/out",),
        )
        report = self.run_tasks([build], browser_device="gl-egl")
        manifest = json.loads(Path(report["steps"][0]["manifest"]).read_text())
        self.assertEqual(manifest["environmentSelection"]["browserDevice"], "gl-egl")

    def test_preflight_probe_sees_the_selected_device(self):
        with patch.dict(
            os.environ, {"IPP_BROWSER_ANGLE": "vulkan", "IPP_BROWSER_SOFTWARE": "1"}
        ):
            command = [
                sys.executable,
                "-c",
                "import os; print(os.getenv('IPP_BROWSER_ANGLE'), os.getenv('IPP_BROWSER_SOFTWARE'))",
            ]
            for device, expected in (
                ("software", "None 1"),
                ("gl-egl", "gl-egl None"),
                (None, "None None"),
            ):
                with self.subTest(device=device):
                    self.assertEqual(
                        probe(command, environment=device_environment(device)), expected
                    )
        with patch("pipeline.runner.inspect", return_value=[]) as inspect:
            task = self.device_task(requirements=("browser",))
            selected = Plan("test", (task.id,), (task,))
            with redirect_stderr(io.StringIO()):
                run_plan(selected, root=self.root, browser_device="vulkan")
        self.assertEqual(
            inspect.call_args.args[3],
            {"IPP_BROWSER_ANGLE": "vulkan", "IPP_BROWSER_SOFTWARE": None},
        )

    def test_retry_inherits_the_device_unless_hardware_overrides_it(self):
        # Only the report and CLI flags vary across these retries. Hash the
        # real checkout once, keeping the snapshot local to this test.
        self.enterContext(patch("pipeline.cli.source_identity", cache(source_identity)))
        report = self.root / "summary.json"
        for previous, extra, expected in (
            ("vulkan", [], "vulkan"),
            ("gl-egl", [], "gl-egl"),
            ("metal", [], "metal"),
            # An automatic run that fell back to software is not detected again.
            ("software", [], "software"),
            # A run without browser steps recorded no device, so the retry detects.
            (None, [], None),
            ("vulkan", ["--hardware", "gl-egl"], "gl-egl"),
            ("vulkan", ["--software"], "software"),
            ("software", ["--hardware", "vulkan"], "vulkan"),
        ):
            report.write_text(
                json.dumps(
                    {
                        "version": 2,
                        "root": str(ROOT),
                        "browser": {"device": previous},
                        "steps": [{"id": "check:catalog", "status": "failed"}],
                    }
                )
            )
            for argv in (
                ["retry", str(report), *extra],
                ["regression", "--retry", str(report), *extra],
            ):
                with self.subTest(argv=argv, previous=previous):
                    with (
                        patch(
                            "pipeline.cli.run_plan", return_value={"status": "passed"}
                        ) as runner,
                        redirect_stderr(io.StringIO()),
                    ):
                        self.assertEqual(main(argv), 0)
                    self.assertEqual(
                        runner.call_args.kwargs["browser_device"], expected
                    )
                    self.assertEqual(
                        runner.call_args.kwargs["browser_choice"],
                        "inherited" if previous and not extra else "requested",
                    )

    def test_device_options_reach_the_runner(self):
        arguments = parser()
        for command in (
            ["regression"],
            ["regression", "--full"],
            ["regression", "--only", "check:catalog"],
            ["test", "cameras"],
            ["check", "repository"],
            ["retry", "summary.json"],
        ):
            with self.subTest(command=command):
                self.assertIsNone(arguments.parse_args(command).device)
                for device in ("vulkan", "gl-egl", "metal"):
                    parsed = arguments.parse_args([*command, "--hardware", device])
                    self.assertEqual(parsed.device, device)
                parsed = arguments.parse_args([*command, "--software"])
                self.assertEqual(parsed.device, "software")
                # The two options are mutually exclusive.
                with redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                    arguments.parse_args(
                        [*command, "--software", "--hardware", "vulkan"]
                    )
        for invalid in (["regression", "--hardware", "software"],):
            with redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                arguments.parse_args(invalid)
        self.assertEqual(
            arguments.parse_args(["benchmark", "browser"]).device, "vulkan"
        )
        # Software parses for native diagnostics; ordinary timing rejects it in planning.
        with self.assertRaisesRegex(ValueError, "ordinary timing requires hardware"):
            make_plan(arguments.parse_args(["benchmark", "browser", "--software"]))
        with redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
            arguments.parse_args(
                ["benchmark", "native", "--software", "--hardware", "vulkan"]
            )

        for argv, expected in (
            (["regression", "--only", "check:catalog"], None),
            (["regression", "--only", "check:catalog", "--software"], "software"),
            (
                ["regression", "--only", "check:catalog", "--hardware", "gl-egl"],
                "gl-egl",
            ),
            (["benchmark", "browser", "--build-only"], "vulkan"),
            (
                [
                    "benchmark",
                    "native",
                    "--scene",
                    "gui-stress",
                    "--instrumented",
                    "--software",
                    "--egl-dir",
                    "/usr/lib64",
                ],
                "software",
            ),
        ):
            with self.subTest(argv=argv):
                with patch(
                    "pipeline.cli.run_plan", return_value={"status": "passed"}
                ) as runner:
                    self.assertEqual(main(argv), 0)
                self.assertEqual(runner.call_args.kwargs["browser_device"], expected)
                self.assertEqual(runner.call_args.kwargs["browser_choice"], "requested")

    def run_browser_plan(self, probe_results, **options):
        """Run one browser step whose browser preflight answers per device."""
        probed = []

        def browser_probe(_cancel, environment):
            device = environment.get("IPP_BROWSER_ANGLE") or "software"
            probed.append(device)
            result = probe_results[device]
            if isinstance(result, Exception):
                raise result
            return result

        task = self.device_task(requirements=("browser",))
        with (
            patch("pipeline.environment.browser_probe", side_effect=browser_probe),
            patch("pipeline.runner.inspect", return_value=[]) as inspect,
            redirect_stderr(io.StringIO()) as console,
        ):
            report = run_plan(
                Plan("test", (task.id,), (task,)), root=self.root, **options
            )
        return report, probed, inspect, console.getvalue()

    def hardware_probe(self, renderer):
        return json.dumps({"unmaskedRenderer": renderer})

    def test_automatic_selection_uses_the_first_hardware_renderer(self):
        refused = ValueError(
            "Error: Hardware WebGL required; received renderer ANGLE (SwiftShader)"
        )
        metal = self.hardware_probe("ANGLE Metal Renderer: Apple M4")
        vulkan = self.hardware_probe("RADV NAVI48")
        for system, results, expected, probes in (
            ("Darwin", {"metal": metal}, "metal", ["metal"]),
            (
                "Darwin",
                {"metal": refused, "vulkan": vulkan},
                "vulkan",
                ["metal", "vulkan"],
            ),
            ("Linux", {"vulkan": vulkan}, "vulkan", ["vulkan"]),
            (
                "Linux",
                {"vulkan": refused, "gl-egl": self.hardware_probe("AMD radeonsi")},
                "gl-egl",
                ["vulkan", "gl-egl"],
            ),
            (
                "Linux",
                {"vulkan": refused, "gl-egl": refused, "metal": metal},
                "metal",
                ["vulkan", "gl-egl", "metal"],
            ),
        ):
            with (
                self.subTest(system=system, expected=expected),
                patch("pipeline.environment.platform.system", return_value=system),
            ):
                report, probed, inspect, console = self.run_browser_plan(results)
                self.assertEqual(probed, probes)
                self.assertEqual(self.seen(), expected)
                self.assertEqual(report["browser"]["device"], expected)
                self.assertEqual(report["browser"]["selection"], "automatic")
                self.assertTrue(report["browser"]["attempts"][-1]["ready"])
                self.assertEqual(
                    report["environmentSelection"]["browserDevice"], expected
                )
                # Detection was the browser preflight; it is not repeated.
                self.assertNotIn("browser", inspect.call_args.args[0])
                self.assertEqual(
                    [r["name"] for r in report["environment"]], ["browser"]
                )
                self.assertIn(f"browser device: {expected} (automatic:", console)
                (self.root / "device").unlink()

    def test_automatic_selection_falls_back_to_software(self):
        refused = ValueError(
            "noise\nError: Hardware WebGL required; received renderer llvmpipe"
        )
        with patch("pipeline.environment.platform.system", return_value="Linux"):
            report, probed, inspect, console = self.run_browser_plan(
                {"vulkan": refused, "gl-egl": refused, "metal": refused}
            )
        self.assertEqual(probed, ["vulkan", "gl-egl", "metal"])
        self.assertIsNone(self.seen())
        self.assertEqual(report["browser"]["device"], "software")
        self.assertEqual(report["browser"]["selection"], "automatic")
        self.assertEqual(
            report["browser"]["attempts"][0]["detail"],
            "Error: Hardware WebGL required; received renderer llvmpipe",
        )
        # The software browser is still checked by the ordinary preflight.
        self.assertIn("browser", inspect.call_args.args[0])
        self.assertEqual(inspect.call_args.args[3]["IPP_BROWSER_ANGLE"], None)
        self.assertIn("browser device: software (automatic: no hardware", console)

    def test_requested_devices_are_not_detected(self):
        for device in ("software", "vulkan"):
            with self.subTest(device=device):
                report, probed, inspect, console = self.run_browser_plan(
                    {}, browser_device=device
                )
                self.assertEqual(probed, [])
                self.assertEqual(report["browser"]["selection"], "requested")
                self.assertIn("browser", inspect.call_args.args[0])
                self.assertIn(f"browser device: {device} (requested with --", console)
                (self.root / "device").unlink()

    def test_requested_hardware_fails_closed(self):
        task = self.device_task(requirements=("browser",))
        failed = [Requirement("browser", False, "Hardware WebGL required", "")]
        with (
            patch("pipeline.runner.select_browser_device") as detect,
            patch("pipeline.runner.inspect", return_value=failed),
            redirect_stderr(io.StringIO()),
        ):
            report = run_plan(
                Plan("test", (task.id,), (task,)),
                root=self.root,
                browser_device="vulkan",
            )
        detect.assert_not_called()
        self.assertEqual(report["status"], "environment_failed")
        self.assertEqual(report["browser"]["device"], "vulkan")
        self.assertFalse((self.root / "device").exists())

    def test_runs_without_browser_steps_select_no_device(self):
        with patch("pipeline.runner.select_browser_device") as detect:
            report = self.run_tasks([self.device_task()])
        detect.assert_not_called()
        self.assertIsNone(report["browser"]["device"])
        self.assertEqual(report["browser"]["reason"], "no browser steps")


if __name__ == "__main__":
    unittest.main()
