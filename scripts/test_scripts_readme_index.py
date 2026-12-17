"""Guardrail: `scripts/README.md` indexes every non-test script, and lists nothing stale."""

from __future__ import annotations

import re
import unittest
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parent
README_PATH = SCRIPTS_DIR / "README.md"
SCRIPT_SUFFIXES = (".py", ".sh", ".ts", ".mjs")
TEST_PREFIX = "test_"
PYTEST_CONFIG_FILES = frozenset({"conftest.py"})
MENTION_RE = re.compile(r"`([A-Za-z0-9_]+\.(?:py|sh|ts|mjs))`")


def indexed_script_names() -> set[str]:
    return {
        name
        for name in MENTION_RE.findall(README_PATH.read_text(encoding="utf-8"))
        if not name.startswith(TEST_PREFIX)
    }


def on_disk_script_names() -> set[str]:
    return {
        p.name
        for p in SCRIPTS_DIR.iterdir()
        if p.is_file()
        and p.suffix in SCRIPT_SUFFIXES
        and not p.name.startswith(TEST_PREFIX)
        and p.name not in PYTEST_CONFIG_FILES
    }


class ScriptsReadmeIndexTests(unittest.TestCase):
    def test_every_script_is_documented(self) -> None:
        missing = sorted(on_disk_script_names() - indexed_script_names())
        self.assertEqual(
            missing, [], f"scripts not documented in scripts/README.md: {missing}"
        )

    def test_readme_mentions_no_deleted_scripts(self) -> None:
        stale = sorted(indexed_script_names() - on_disk_script_names())
        self.assertEqual(
            stale, [], f"scripts/README.md references missing scripts: {stale}"
        )


if __name__ == "__main__":
    unittest.main()
