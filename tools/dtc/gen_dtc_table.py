#!/usr/bin/env python3
"""Generate core/src/dtc/dtc_descriptions_table.inc from generic_dtc_ptbr.tsv.

The TSV is the source of truth for the offline pt-BR descriptions of generic
(SAE J2012 / ISO 15031-6) DTCs. Each non-comment line has six TAB-separated
columns: code, pt-BR description, English reference title, comma-separated
source ids (declared in sources.toml), validation status and a free note.

Usage:
    python3 tools/dtc/gen_dtc_table.py           # (re)write the .inc
    python3 tools/dtc/gen_dtc_table.py --check   # fail if the .inc is out of date (CI)
"""

from __future__ import annotations

import argparse
import itertools
import re
import sys
import tomllib
from pathlib import Path

SCRIPT_DIR = Path(__file__).resolve().parent
REPO_ROOT = SCRIPT_DIR.parent.parent
DEFAULT_TSV = SCRIPT_DIR / "generic_dtc_ptbr.tsv"
DEFAULT_SOURCES = SCRIPT_DIR / "sources.toml"
DEFAULT_OUT = REPO_ROOT / "core" / "src" / "dtc" / "dtc_descriptions_table.inc"

CODE_RE = re.compile(r"^[PCBU][0-3][0-9A-F]{3}$")
MAX_DESCRIPTION_BYTES = 200
COLUMNS = 6
STATUSES = frozenset({"validado", "revisado", "corrigido", "incluido", "referencia_insuficiente"})
# A description counts as confirmed when at least this many independent
# sources agree and the audit did not flag the reference as insufficient.
MIN_CONFIRMING_SOURCES = 2

HEADER = """\
// GENERATED FILE - DO NOT EDIT.
// Source: tools/dtc/generic_dtc_ptbr.tsv
// Regenerate with: python3 tools/dtc/gen_dtc_table.py
// CI checks it with: python3 tools/dtc/gen_dtc_table.py --check
//
// Sorted (ASCII order by code) {code, description, confirmed} entries, included
// inside a std::to_array<DtcEntry>({...}) initializer by
// core/src/dtc/descriptions.cpp. "confirmed" is false when fewer than two
// reference sources back the description (see tools/dtc/sources.toml).
"""


class TsvError(Exception):
    """Raised when the TSV source is invalid."""


def load_source_ids(path: Path) -> frozenset[str]:
    """Return the ids of the citable sources declared in sources.toml."""
    try:
        data = tomllib.loads(path.read_text(encoding="utf-8"))
    except (OSError, tomllib.TOMLDecodeError) as exc:
        raise TsvError(f"{path}: {exc}") from exc
    sources = data.get("sources", {})
    for source_id, info in sources.items():
        for key in ("url", "commit", "license", "files"):
            if not info.get(key):
                raise TsvError(f"{path}: source {source_id!r} has no {key!r}")
    if not sources:
        raise TsvError(f"{path}: no [sources.*] tables")
    return frozenset(sources)


def parse_tsv(path: Path, source_ids: frozenset[str]) -> list[tuple[str, str, bool]]:
    """Read and validate the TSV, returning (code, description, confirmed) in file order."""
    try:
        text = path.read_bytes().decode("utf-8")
    except UnicodeDecodeError as exc:
        raise TsvError(f"{path}: not valid UTF-8 ({exc})") from exc

    errors: list[str] = []
    entries: list[tuple[str, str, bool]] = []
    seen: dict[str, int] = {}

    for lineno, raw in enumerate(text.split("\n"), start=1):
        line = raw.rstrip("\r")
        if not line.strip() or line.startswith("#"):
            continue
        fields = line.split("\t")
        if len(fields) != COLUMNS:
            errors.append(
                f"{path}:{lineno}: expected {COLUMNS} tab-separated columns, got {len(fields)}"
            )
            continue
        code, description = fields[0], fields[1].strip()
        reference, sources_field, status = fields[2], fields[3], fields[4]
        if not CODE_RE.match(code):
            errors.append(f"{path}:{lineno}: invalid code {code!r} (expected {CODE_RE.pattern})")
            continue
        if not description:
            errors.append(f"{path}:{lineno}: empty description for {code}")
            continue
        if description != fields[1]:
            errors.append(f"{path}:{lineno}: description of {code} has leading/trailing spaces")
            continue
        if any(ord(ch) < 0x20 or ch in '"\\' for ch in description):
            errors.append(f"{path}:{lineno}: {code}: control characters, quotes or backslashes")
            continue
        if len(description.encode("utf-8")) > MAX_DESCRIPTION_BYTES:
            errors.append(f"{path}:{lineno}: {code}: over {MAX_DESCRIPTION_BYTES} bytes")
            continue
        if not reference.strip():
            errors.append(f"{path}:{lineno}: {code}: empty reference title")
            continue
        sources = sources_field.split(",") if sources_field else []
        unknown = [s for s in sources if s not in source_ids]
        if not sources or unknown:
            errors.append(
                f"{path}:{lineno}: {code}: unknown or missing sources {unknown or sources}"
            )
            continue
        if len(set(sources)) != len(sources):
            errors.append(f"{path}:{lineno}: {code}: repeated source")
            continue
        if status not in STATUSES:
            errors.append(f"{path}:{lineno}: {code}: invalid status {status!r}")
            continue
        if status != "referencia_insuficiente" and len(sources) < MIN_CONFIRMING_SOURCES:
            errors.append(
                f"{path}:{lineno}: {code}: status {status!r} needs {MIN_CONFIRMING_SOURCES} "
                "sources; use referencia_insuficiente"
            )
            continue
        if code in seen:
            errors.append(f"{path}:{lineno}: duplicate code {code} (first on line {seen[code]})")
            continue
        seen[code] = lineno
        confirmed = status != "referencia_insuficiente"
        entries.append((code, description, confirmed))

    codes = [code for code, _, _ in entries]
    for prev, cur in itertools.pairwise(codes):
        if cur < prev:
            errors.append(f"{path}: not sorted: {cur} comes after {prev}")

    if not entries:
        errors.append(f"{path}: no entries")

    if errors:
        raise TsvError("\n".join(errors))
    return entries


def render(entries: list[tuple[str, str, bool]]) -> str:
    """Render the C++ initializer list for the table."""
    lines = [HEADER]
    lines.extend(
        f'{{.code = "{code}", .description = "{description}", '
        f".confirmed = {'true' if confirmed else 'false'}}},"
        for code, description, confirmed in entries
    )
    return "\n".join(lines) + "\n"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--tsv", type=Path, default=DEFAULT_TSV, help="TSV source")
    parser.add_argument("--sources", type=Path, default=DEFAULT_SOURCES, help="sources.toml")
    parser.add_argument("--out", type=Path, default=DEFAULT_OUT, help="generated .inc")
    parser.add_argument(
        "--check",
        action="store_true",
        help="do not write; exit 1 if the .inc is missing or out of date",
    )
    args = parser.parse_args(argv)

    try:
        entries = parse_tsv(args.tsv, load_source_ids(args.sources))
    except TsvError as exc:
        print(exc, file=sys.stderr)
        return 2

    content = render(entries)

    if args.check:
        try:
            current = args.out.read_text(encoding="utf-8")
        except FileNotFoundError:
            current = None
        if current != content:
            print(
                f"{args.out} is out of date; run: python3 tools/dtc/gen_dtc_table.py",
                file=sys.stderr,
            )
            return 1
        print(f"{args.out} is up to date ({len(entries)} entries)")
        return 0

    args.out.parent.mkdir(parents=True, exist_ok=True)
    with args.out.open("w", encoding="utf-8", newline="\n") as handle:
        handle.write(content)
    print(f"wrote {args.out} ({len(entries)} entries)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
