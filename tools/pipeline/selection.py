"""Conservative changed-file selection; uncertainty is visible before execution."""

import os
from pathlib import Path
import subprocess

from .catalog import GLES_CHECKS, SUITES, suite_ids
from .model import ROOT
from .product_reads import (
    RELATIVE_IMPORT,
    SOURCE_SUFFIXES,
    resolve_source,
    source_index,
)


def changed_files(base: str | None = None) -> list[str]:
    reference = "HEAD"
    if base:
        reference = subprocess.run(
            ["git", "merge-base", "HEAD", base],
            cwd=ROOT,
            capture_output=True,
            text=True,
            check=True,
        ).stdout.strip()
    tracked = subprocess.run(
        ["git", "diff", "--name-only", "-z", reference],
        cwd=ROOT,
        capture_output=True,
        check=True,
    ).stdout
    untracked = subprocess.run(
        ["git", "ls-files", "--others", "--exclude-standard", "-z"],
        cwd=ROOT,
        capture_output=True,
        check=True,
    ).stdout
    return sorted(set(os.fsdecode(tracked + untracked).split("\0")) - {""})


def owns(root: str, path: str) -> bool:
    """Directory roots end with a slash; any other root names one file."""
    return path.startswith(root) if root.endswith("/") else path == root


def shared_test_owners(paths: list[str]) -> dict[str, set[str]]:
    """Follow relative imports from test helpers back to suite entries and pages.

    Compare emitted names so even a deleted .ts or .tsx helper can be found
    through its .js imports. Type-only imports matter for test builds too.
    """

    def emitted(path: Path) -> Path:
        if path.suffix == ".mts":
            return path.with_suffix(".mjs")
        return path.with_suffix(".js") if path.suffix in (".ts", ".tsx") else path

    shared = [
        path
        for path in paths
        if path.startswith("tests/")
        and (
            path.startswith("tests/harness/")
            or "/fixtures/" in path
            or "/support/" in path
        )
        and Path(path).suffix in SOURCE_SUFFIXES
    ]
    if not shared:
        return {}

    importers: dict[Path, set[Path]] = {}
    for source in (ROOT / "tests").rglob("*"):
        if source.suffix not in SOURCE_SUFFIXES or not source.is_file():
            continue
        for specifier in RELATIVE_IMPORT.findall(source.read_text(errors="replace")):
            dependency = emitted((source.parent / specifier).resolve())
            importers.setdefault(dependency, set()).add(source)

    index = source_index()
    entries: dict[Path, set[str]] = {}
    for name, suite in SUITES.items():
        arguments = [*suite.get("files", [])]
        for command in suite.get("commands", []):
            arguments.extend(command["command"])
        for argument in arguments:
            entry = resolve_source(argument, index)
            if entry is not None:
                entries.setdefault(entry, set()).add(name)

    result: dict[str, set[str]] = {}
    for path in shared:
        pending = [ROOT / path]
        seen: set[Path] = set()
        owners = result[path] = set()
        while pending:
            source = pending.pop()
            if source in seen:
                continue
            seen.add(source)
            owners.update(entries.get(source, ()))
            relative = source.relative_to(ROOT).as_posix()
            for name, suite in SUITES.items():
                if any(owns(root, relative) for root in suite.get("sourceRoots", [])):
                    owners.add(name)
            pending.extend(importers.get(emitted(source), ()))
    return result


def affected(
    paths: list[str], explicit_suites: list[str]
) -> tuple[list[str], list[str]]:
    ids = ["check:repository", "check:catalog", "check:diff"]
    notes = []
    uncertain = []
    consumers = shared_test_owners(paths)
    for path in paths:
        suffix = Path(path).suffix
        if suffix == ".md":
            ids.append("check:format-md")
        elif suffix == ".py":
            ids.extend(["check:format-python", "check:python-types"])
        elif suffix == ".rs":
            ids.append("check:format-rust")
        elif suffix in (".ts", ".tsx", ".js", ".mjs"):
            ids.append("check:format-js")
        if suffix == ".md":
            continue
        # Declared owners add to the conservative area rules below; a file
        # without either still needs an explicit suite.
        owners = [
            name
            for name, suite in SUITES.items()
            if name in consumers.get(path, ())
            or any(owns(root, path) for root in suite.get("sourceRoots", []))
        ]
        if owners:
            ids.extend(suite_ids(owners))
        # Native GLES checks declare the example sources they run.
        checks = [
            record["id"]
            for record in GLES_CHECKS
            if any(owns(root, path) for root in record.get("sourceRoots", []))
        ]
        ids.extend(checks)
        # A declared test file selects itself, whatever its naming.
        declared = f"dist/{path[:-3]}.js" if path.endswith(".ts") else path
        tests = [
            declared for suite in SUITES.values() if declared in suite.get("files", [])
        ]
        ids.extend(f"test:{test}" for test in dict.fromkeys(tests))
        owned = bool(owners or checks or tests)
        if path.startswith(("tools/pipeline/", "tools/tests/", ".github/")) or path in (
            "tools/ipp.py",
            "mypy.ini",
            ".python-version",
            "requirements-dev.txt",
        ):
            ids.extend(suite_ids(["runner"]))
        elif path.startswith("packages/ipp-react/"):
            ids.extend(suite_ids(["react", "canvas"]))
        elif path.startswith("packages/ipp-client/"):
            ids.extend(suite_ids(["client", "native", "browser"]))
        elif path.endswith(".test.ts") or path.endswith(".test.mjs"):
            if not owned:
                uncertain.append(path)
        elif path in (
            "package.json",
            "package-lock.json",
            "biome.json",
            ".prettierrc.json",
            "ruff.toml",
        ):
            ids.extend(["check:format-js", "check:format-python", "check:format-md"])
            ids.extend(suite_ids(["runner"]))
        elif path == "tools/check_workspace.py":
            ids.append("check:workspace")
        elif path == "tools/check_repo.py":
            ids.append("check:repository")
        elif path.startswith("tools/checks/"):
            # The repository check's libraries have unit tests in the runner suite.
            ids.append("check:repository")
            ids.extend(suite_ids(["runner"]))
        elif not owned:
            uncertain.append(path)
    if uncertain and not explicit_suites:
        raise ValueError(
            "Select affected coverage with --suite for these changes: "
            + ", ".join(uncertain[:12])
        )
    if uncertain:
        notes.append(
            "Explicit suites cover changes without a precise automatic mapping: "
            + ", ".join(uncertain)
        )
    notes.append(
        f"Selected checks from {len(paths)} changed files; no full regression was inferred."
    )
    return list(dict.fromkeys(ids)), notes
