#!/usr/bin/env python3
"""Fail if a QML file has unbalanced braces.

An extra or missing `}` keeps the full player panel from loading, while the
bar mini-player can still run.
"""

from __future__ import annotations

import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def qml_files() -> list[Path]:
    files = list(ROOT.glob("*.qml"))
    files.extend(ROOT.glob("qml/*.qml"))
    return sorted(files)


def mask_comments_and_strings(source: str) -> str:
    chars = list(source)
    i = 0
    n = len(chars)
    while i < n:
        if chars[i] == "/" and i + 1 < n and chars[i + 1] == "/":
            while i < n and chars[i] != "\n":
                chars[i] = " "
                i += 1
            continue
        if chars[i] in "\"'":
            quote = chars[i]
            chars[i] = " "
            i += 1
            while i < n:
                if chars[i] == "\\":
                    chars[i] = " "
                    i += 1
                    if i < n:
                        chars[i] = " "
                        i += 1
                    continue
                if chars[i] == quote or chars[i] == "\n":
                    if chars[i] == quote:
                        chars[i] = " "
                        i += 1
                    break
                chars[i] = " "
                i += 1
            continue
        i += 1
    return "".join(chars)


def brace_problem(path: Path) -> str | None:
    source = path.read_text(encoding="utf-8")
    skeleton = mask_comments_and_strings(source)
    depth = 0
    line = 1
    for char in skeleton:
        if char == "\n":
            line += 1
            continue
        if char == "{":
            depth += 1
        elif char == "}":
            depth -= 1
            if depth < 0:
                rel = path.relative_to(ROOT)
                return f"UNBALANCED {rel}:{line} extra '}}'"
    if depth != 0:
        rel = path.relative_to(ROOT)
        return f"UNBALANCED {rel}: {depth} unclosed '{{'"
    return None


def main() -> int:
    problems = [problem for path in qml_files() if (problem := brace_problem(path))]
    if problems:
        print("\n".join(problems))
        return 1
    print("qml braces: ok")
    return 0


if __name__ == "__main__":
    sys.exit(main())
