"""Tests of tools/dtc/gen_dtc_table.py."""

from __future__ import annotations

import importlib.util
import shutil
from pathlib import Path
from types import ModuleType

import pytest

DTC_DIR = Path(__file__).resolve().parent.parent / "dtc"
IDS = frozenset({"a", "b"})
GOOD = "P0133\tSensor lento\tO2 Sensor Slow\ta,b\tvalidado\t"


def load() -> ModuleType:
    spec = importlib.util.spec_from_file_location("gen_dtc_table", DTC_DIR / "gen_dtc_table.py")
    assert spec and spec.loader
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


gen = load()


def write(tmp_path: Path, *lines: str) -> Path:
    path = tmp_path / "codes.tsv"
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")
    return path


def test_parses_comments_and_confirmation(tmp_path: Path) -> None:
    single = "P0134\tSem atividade\tNo Activity\ta\treferencia_insuficiente\tnota"
    entries = gen.parse_tsv(write(tmp_path, "# comentário", "", GOOD, single), IDS)
    assert entries == [("P0133", "Sensor lento", True), ("P0134", "Sem atividade", False)]


@pytest.mark.parametrize(
    ("line", "message"),
    [
        ("P0133\tfalta coluna", "tab-separated columns"),
        (GOOD.replace("P0133", "X0133"), "invalid code"),
        (GOOD.replace("P0133", "p0133"), "invalid code"),
        (GOOD.replace("Sensor lento", ""), "empty description"),
        (GOOD.replace("Sensor lento", " Sensor"), "leading/trailing spaces"),
        (GOOD.replace("Sensor lento", 'Sensor "x"'), "quotes"),
        (GOOD.replace("Sensor lento", "ç" * 101), "over 200 bytes"),
        (GOOD.replace("O2 Sensor Slow", ""), "empty reference"),
        (GOOD.replace("a,b", "a,x"), "unknown or missing sources"),
        (GOOD.replace("a,b", ""), "unknown or missing sources"),
        (GOOD.replace("a,b", "a,a"), "repeated source"),
        (GOOD.replace("a,b", "a"), "needs 2 sources"),
        (GOOD.replace("validado", "talvez"), "invalid status"),
    ],
)
def test_rejects_invalid_lines(tmp_path: Path, line: str, message: str) -> None:
    with pytest.raises(gen.TsvError, match=message):
        gen.parse_tsv(write(tmp_path, line), IDS)


def test_rejects_duplicates_wrong_order_and_empty_files(tmp_path: Path) -> None:
    with pytest.raises(gen.TsvError, match="duplicate code"):
        gen.parse_tsv(write(tmp_path, GOOD, GOOD), IDS)
    with pytest.raises(gen.TsvError, match="not sorted"):
        gen.parse_tsv(write(tmp_path, GOOD, GOOD.replace("P0133", "P0100")), IDS)
    with pytest.raises(gen.TsvError, match="no entries"):
        gen.parse_tsv(write(tmp_path, "# nada"), IDS)


def test_rejects_text_that_is_not_utf8(tmp_path: Path) -> None:
    path = tmp_path / "codes.tsv"
    path.write_bytes(GOOD.replace("lento", "não").encode("latin-1"))
    with pytest.raises(gen.TsvError, match="not valid UTF-8"):
        gen.parse_tsv(path, IDS)


def test_sources_need_license_and_commit(tmp_path: Path) -> None:
    path = tmp_path / "sources.toml"
    path.write_text('[sources.a]\nurl = "x"\ncommit = "y"\nfiles = ["z"]\n', encoding="utf-8")
    with pytest.raises(gen.TsvError, match="license"):
        gen.load_source_ids(path)
    path.write_text("", encoding="utf-8")
    with pytest.raises(gen.TsvError, match="no \\[sources"):
        gen.load_source_ids(path)


def test_render_is_a_cpp_initializer() -> None:
    text = gen.render([("P0133", "Sensor lento", True), ("P0134", "Outro", False)])
    assert text.startswith("// GENERATED FILE")
    assert '{.code = "P0133", .description = "Sensor lento", .confirmed = true},' in text
    assert '{.code = "P0134", .description = "Outro", .confirmed = false},' in text


def test_check_detects_missing_and_outdated_output(tmp_path: Path) -> None:
    out = tmp_path / "table.inc"
    args = ["--out", str(out)]
    assert gen.main([*args, "--check"]) == 1
    assert not out.exists()
    assert gen.main(args) == 0
    assert gen.main([*args, "--check"]) == 0
    out.write_text("old", encoding="utf-8")
    assert gen.main([*args, "--check"]) == 1
    assert out.read_text(encoding="utf-8") == "old"


def test_invalid_source_writes_nothing(tmp_path: Path) -> None:
    out = tmp_path / "table.inc"
    shutil.copy(DTC_DIR / "sources.toml", tmp_path)
    tsv = write(tmp_path, GOOD)  # cites sources that sources.toml does not declare
    assert gen.main(["--tsv", str(tsv), "--out", str(out)]) == 2
    assert not out.exists()


def test_checked_in_table_is_up_to_date() -> None:
    assert gen.main(["--check"]) == 0
