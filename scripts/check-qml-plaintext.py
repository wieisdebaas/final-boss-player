#!/usr/bin/env python3
"""Fail if a QML Text that shows library data omits Text.PlainText.

Qt Quick Text defaults to AutoText. Tags that look like HTML can load remote
images (GHSA-gr7g-hm6g-76j7). BarWidget.qml is the intended pattern.
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SKIP_FILES = {"KeyboardHelp.qml"}

# Match the text binding, not titleColor / duration_ms / shortcut copy.
MARKERS = [
    re.compile(r"modelData\.(title|artist|album|genre|name)\b"),
    re.compile(r"album_artist\b"),
    re.compile(r"service\.title\b"),
    re.compile(r"root\.title(?!Color)\b"),
    re.compile(r"root\.artist\b"),
    re.compile(r"footerByline\.(artistName|albumName|genreName)\b"),
    re.compile(r"secondaryOf\s*\("),
    re.compile(r"selected\.name\b"),
    re.compile(r"toast\.message\b"),
    re.compile(r"pathOf\s*\("),
    re.compile(r"errorText\b"),
    re.compile(r"statusText\b"),
    re.compile(r"emptyText\b"),
    re.compile(r"folderRow\.modelData\b"),
]


def qml_files() -> list[Path]:
    files = list(ROOT.glob("*.qml"))
    files.extend(ROOT.glob("qml/*.qml"))
    return sorted(path for path in files if path.name not in SKIP_FILES)


def mask_comments_and_strings(source: str) -> str:
    """Blank // comments and quoted text. The result stays the same length,
    so brace indexes still point at the original source."""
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


def text_blocks(source: str) -> list[tuple[int, str]]:
    """Return (1-based line, block text) for each Text { ... } object."""
    skeleton = mask_comments_and_strings(source)
    blocks: list[tuple[int, str]] = []
    for match in re.finditer(r"\bText\s*\{", skeleton):
        start = match.start()
        depth = 0
        end = None
        for index in range(match.end() - 1, len(skeleton)):
            char = skeleton[index]
            if char == "{":
                depth += 1
            elif char == "}":
                depth -= 1
                if depth == 0:
                    end = index + 1
                    break
        if end is None:
            continue
        line = source[:start].count("\n") + 1
        blocks.append((line, source[start:end]))
    return blocks


def text_binding(block: str) -> str:
    """The Text item's own text: value. Ignores visible, color, and child objects.

    A literal such as LibraryPage's "Add a music folder" mentions errorText only
    in visible:. That must not count. The value runs until the next direct
    property, the next child object, or the end of this Text.
    """
    skeleton = mask_comments_and_strings(block)
    depth = 0
    i = 0
    n = len(skeleton)
    start = None
    while i < n:
        char = skeleton[i]
        if char == "{":
            depth += 1
            i += 1
            continue
        if char == "}":
            depth -= 1
            i += 1
            continue
        if depth == 1 and skeleton.startswith("text", i):
            prev_ok = i == 0 or not (skeleton[i - 1].isalnum() or skeleton[i - 1] == "_")
            j = i + 4
            next_ok = j >= n or not (skeleton[j].isalnum() or skeleton[j] == "_")
            if prev_ok and next_ok:
                while j < n and skeleton[j] in " \t":
                    j += 1
                if j < n and skeleton[j] == ":":
                    start = j + 1
                    break
        i += 1
    if start is None:
        return ""
    depth = 1
    k = start
    while k < n:
        char = skeleton[k]
        if char == "{":
            depth += 1
        elif char == "}":
            depth -= 1
            if depth == 0:
                return block[start:k]
        elif depth == 1 and char == "\n":
            look = k + 1
            while look < n and skeleton[look] in " \t":
                look += 1
            if look < n and (skeleton[look].isalpha() or skeleton[look] == "_"):
                end_ident = look + 1
                while end_ident < n and (skeleton[end_ident].isalnum() or skeleton[end_ident] == "_"):
                    end_ident += 1
                colon = end_ident
                while colon < n and skeleton[colon] in " \t":
                    colon += 1
                if colon < n and skeleton[colon] in ":{":
                    return block[start:k]
        k += 1
    return block[start:]


def missing(path: Path) -> list[str]:
    source = path.read_text(encoding="utf-8")
    found: list[str] = []
    for line, block in text_blocks(source):
        if "textFormat: Text.PlainText" in block:
            continue
        binding = text_binding(block)
        for marker in MARKERS:
            hit = marker.search(binding)
            if hit:
                rel = path.relative_to(ROOT)
                found.append(f"MISSING {rel}:{line} {hit.group(0)}")
                break
    return found


def main() -> int:
    problems: list[str] = []
    for path in qml_files():
        problems.extend(missing(path))
    if problems:
        print("\n".join(problems))
        return 1
    print("qml plaintext: ok")
    return 0


if __name__ == "__main__":
    sys.exit(main())
