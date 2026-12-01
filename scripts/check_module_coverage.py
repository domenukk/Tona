#!/usr/bin/env python3
"""Verify that all TonaRackModule implementations are covered in verify_ui_ports.rs."""

from __future__ import annotations

import os
import re
import sys
from typing import Final

SRC_DIR: Final[str] = "crates/tonarack/src/modules"
TEST_FILE: Final[str] = "crates/tonarack/tests/ui_interaction/verify_ui_ports.rs"
MODULE_IMPL_RE: Final[re.Pattern[str]] = re.compile(
    r"impl.*TonaRackModule.*for\s+(\w+)"
)


def find_modules(src_dir: str) -> set[str]:
    """Scan `src_dir` for all `TonaRackModule` trait implementations."""
    modules: set[str] = set()

    for root, _dirs, files in os.walk(src_dir):
        for file in files:
            if not file.endswith(".rs"):
                continue
            path = os.path.join(root, file)
            try:
                with open(path, encoding="utf-8") as handle:
                    for line in handle:
                        match = MODULE_IMPL_RE.search(line)
                        if match:
                            modules.add(match.group(1))
            except (OSError, UnicodeDecodeError) as err:
                print(f"Warning: Could not read {path}: {err}")
    return modules


def check_test_file(test_file: str, modules: set[str]) -> list[str]:
    """Return sorted module names that are missing from `test_file`."""
    missing_modules: list[str] = []
    try:
        with open(test_file, encoding="utf-8") as handle:
            content = handle.read()
            for module in sorted(modules):
                if not re.search(rf"\b{re.escape(module)}\b", content):
                    missing_modules.append(module)
    except FileNotFoundError:
        print(f"Error: Test file {test_file} not found.")
        sys.exit(1)

    return missing_modules


def main() -> None:
    """Entry point for module port coverage verification."""
    print(f"Scanning for modules in {SRC_DIR}...")
    modules = find_modules(SRC_DIR)
    print(f"Found {len(modules)} modules.")

    print(f"Checking coverage in {TEST_FILE}...")
    missing = check_test_file(TEST_FILE, modules)

    if missing:
        print("Error: The following modules are missing from verify_ui_ports.rs:")
        for module_name in missing:
            print(f"  - {module_name}")
        sys.exit(1)

    print("Success: All modules are covered in verify_ui_ports.rs")


if __name__ == "__main__":
    main()
