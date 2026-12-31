#!/usr/bin/env python3
"""Reject stale unified-diff hunk sizes before git apply can truncate added files."""
from pathlib import Path
import re
import sys

HUNK = re.compile(r"^@@ -\d+(?:,(\d+))? \+\d+(?:,(\d+))? @@")


def check(path):
    errors = []
    header = None
    old = new = 0

    def finish():
        if header is not None:
            line, expected_old, expected_new = header
            if (old, new) != (expected_old, expected_new):
                errors.append(
                    f"{path}:{line}: expected {expected_old}/{expected_new} old/new lines, "
                    f"found {old}/{new}"
                )

    for line_number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        match = HUNK.match(line)
        if match:
            finish()
            header = (line_number, int(match[1] or 1), int(match[2] or 1))
            old = new = 0
        elif line.startswith(("diff ", "--- ", "+++ ")):
            finish()
            header = None
        elif header is not None:
            if line.startswith(" "):
                old += 1
                new += 1
            elif line.startswith("-"):
                old += 1
            elif line.startswith("+"):
                new += 1
            elif not line.startswith("\\"):
                finish()
                header = None
    finish()
    return errors


if __name__ == "__main__":
    switch = Path(__file__).resolve().parents[1]
    paths = [Path(p) for p in sys.argv[1:]] or sorted(switch.glob("patches/*.patch"))
    paths += [] if sys.argv[1:] else [switch / "std/std.patch"]
    errors = [error for path in paths for error in check(path)]
    if errors:
        sys.exit("\n".join(errors))
    print(f"Checked {len(paths)} Switch patches: hunk sizes match.")
