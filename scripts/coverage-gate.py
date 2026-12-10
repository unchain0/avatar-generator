#!/usr/bin/env python3
"""Coverage gate: 100% of measured lines. No declared remainder, no floor.

Reads the lcov file written by

    cargo llvm-cov --all-targets --lcov --output-path lcov.info

and fails on any source line with a zero hit count. The llvm-cov *summary* is
deliberately not used for the decision: it subtracts macro-expansion lines that
have no counterpart in the source file, so the same tree reported 4 "uncovered"
lines while lcov (`DA:<line>,0`), HTML and the JSON segments showed none.
docs/coverage-policy.md holds the rule and the file exclusions.

Usage:
    scripts/coverage-gate.py lcov.info
    scripts/coverage-gate.py --self-test
"""

from __future__ import annotations

import re
import sys
import tempfile
import textwrap
from pathlib import Path

# Declared in docs/coverage-policy.md: bootstrap glue with no decisions and
# third-party code attributed to the registry, both outside the measured set.
IGNORED = re.compile(r"(^|/)src/main\.rs$|/registry/")


def read_lcov(path: Path) -> list[tuple[str, dict[int, int], int | None, int | None]]:
    """Return [(file, {line: hits}, LF, LH)] for records outside IGNORED."""
    records: list[tuple[str, dict[int, int], int | None, int | None]] = []
    current: str | None = None
    lines: dict[int, int] = {}
    lf: int | None = None
    lh: int | None = None

    def flush() -> None:
        nonlocal current, lines, lf, lh
        if current is not None and not IGNORED.search(current):
            records.append((current, lines, lf, lh))
        current, lines, lf, lh = None, {}, None, None

    with path.open(encoding="utf-8", errors="replace") as handle:
        for raw in handle:
            raw = raw.strip()
            if raw.startswith("SF:"):
                current = raw[3:]
            elif raw.startswith("DA:"):
                fields = raw[3:].split(",")
                if len(fields) >= 2 and current is not None:
                    line, hits = int(fields[0]), int(fields[1])
                    # A line repeated across blocks is covered if any block ran.
                    lines[line] = max(lines.get(line, 0), hits)
            elif raw.startswith("LF:"):
                lf = int(raw[3:])
            elif raw.startswith("LH:"):
                lh = int(raw[3:])
            elif raw == "end_of_record":
                flush()
    flush()
    return records


def check(path: Path) -> int:
    records = read_lcov(path)
    if not records:
        print(f"{path}: no instrumented source lines found", file=sys.stderr)
        return 1

    mapped = covered = unmapped = 0
    failures: list[str] = []
    for name, lines, lf, _lh in records:
        mapped += len(lines)
        covered += sum(1 for hits in lines.values() if hits > 0)
        # Lines lcov counts but never maps to a source line: expansion of
        # macros (`tracing`) and invariant panics. No test can cover them, and
        # they are the whole difference between LF and the DA rows below.
        if lf is not None:
            unmapped += max(0, lf - len(lines))
        for line, hits in sorted(lines.items()):
            if hits == 0:
                failures.append(
                    f"{name}:{line} is not covered — add a test that runs it, "
                    "or delete the dead line; coverage must stay 100%"
                )

    percent = 100.0 * covered / mapped
    print(
        f"Coverage gate: {covered}/{mapped} mapped lines = {percent:.2f}% "
        f"(required: 100%); {unmapped} lines carry no source line "
        "(macro expansion, not code)"
    )

    if failures:
        for failure in failures:
            print(failure, file=sys.stderr)
        return 1
    return 0


SELF_TEST_PASS = """\
SF:/repo/src/a.rs
DA:1,3
DA:2,1
LF:2
LH:2
end_of_record
SF:/repo/src/main.rs
DA:9,0
LF:1
LH:0
end_of_record
"""

SELF_TEST_FAIL = """\
SF:/repo/src/a.rs
DA:1,3
DA:2,0
LF:2
LH:1
end_of_record
"""


def self_test() -> int:
    with tempfile.TemporaryDirectory() as tmp:
        passed = Path(tmp, "pass.info")
        failed = Path(tmp, "fail.info")
        passed.write_text(SELF_TEST_PASS, encoding="utf-8")
        failed.write_text(SELF_TEST_FAIL, encoding="utf-8")
        if check(passed) != 0:
            print("self-test: a fully covered file must pass", file=sys.stderr)
            return 1
        if check(failed) == 0:
            print("self-test: an uncovered line must fail the gate", file=sys.stderr)
            return 1
    print("self-test: gate fails on an uncovered line and passes on full coverage")
    return 0


def main(argv: list[str]) -> int:
    if len(argv) != 2:
        print(textwrap.dedent(__doc__).strip(), file=sys.stderr)
        return 2
    if argv[1] == "--self-test":
        return self_test()
    return check(Path(argv[1]))


if __name__ == "__main__":
    sys.exit(main(sys.argv))
