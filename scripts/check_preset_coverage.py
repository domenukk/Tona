#!/usr/bin/env python3
import os
import re
import sys
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
os.chdir(REPO_ROOT)

# Paths
PRESETS_DIR = "assets/presets"
LIBRARY_FILE = "crates/tonarack/src/ui/library/mod.rs"
TEST_FILE = "crates/tonarack/tests/presets_test.rs"


def get_preset_files():
    presets = []
    for file in os.listdir(PRESETS_DIR):
        if file.endswith(".json"):
            # Convert snake_case or filename to PascalCase for the enum
            name = os.path.splitext(file)[0]
            # Special case for eurorack_vibes -> EurorackVibes
            parts = name.split("_")
            pascal = "".join(p.capitalize() for p in parts)
            presets.append((file, pascal))
    return presets


def check_file_contains(path, pascals):
    missing = []
    try:
        with open(path, "r", encoding="utf-8") as f:
            content = f.read()
            for _, pascal in pascals:
                if pascal not in content:
                    missing.append(pascal)
    except FileNotFoundError:
        print(f"Error: File {path} not found.")
        sys.exit(1)
    return missing


def main():
    print(f"Scanning {PRESETS_DIR}...")
    presets = get_preset_files()
    print(f"Found {len(presets)} preset files.")

    print(f"Checking registration in {LIBRARY_FILE}...")
    missing_lib = check_file_contains(LIBRARY_FILE, presets)

    print(f"Checking coverage in {TEST_FILE}...")
    missing_test = check_file_contains(TEST_FILE, presets)

    error = False
    if missing_lib:
        print(f"Error: Missing registration in {LIBRARY_FILE}:")
        for m in missing_lib:
            print(f"  - {m}")
        error = True

    if missing_test:
        print(f"Error: Missing test coverage in {TEST_FILE}:")
        for m in missing_test:
            print(f"  - {m}")
        error = True

    if error:
        sys.exit(1)
    else:
        print("Success: All presets are registered and tested!")


if __name__ == "__main__":
    main()
