#!/usr/bin/env python3
import os
import re
import sys

# Configuration
MODULES_DIR = "crates/tonband/src/modules"
TEST_DIRS = ["tests", "crates/tonband/tests"]


def to_camel_case(snake_str):
    return "".join(x.title() for x in snake_str.split("_"))


def main():
    if not os.path.exists(MODULES_DIR):
        print(f"Error: Modules directory not found at {MODULES_DIR}")
        sys.exit(1)

    # 1. Identify Modules
    modules = []
    for filename in os.listdir(MODULES_DIR):
        if filename.endswith(".rs") and filename != "mod.rs":
            module_name = filename[:-3]
            struct_name = to_camel_case(module_name) + "Node"  # Heuristic
            modules.append(
                {
                    "name": module_name,
                    "file": os.path.join(MODULES_DIR, filename),
                    "struct": struct_name,
                }
            )

    print(f"Found {len(modules)} modules.")

    # 2. Scan for Tests
    # We look for:
    # A. Inline tests in the module file (#[test])
    # B. Test files in tests/ that mention the module name or struct

    # Load all test files content for scanning
    # Load all test files content for scanning
    test_files_content = {}
    for test_dir in TEST_DIRS:
        if os.path.exists(test_dir):
            for root, _, files in os.walk(test_dir):
                for file in files:
                    if file.endswith(".rs"):
                        path = os.path.join(root, file)
                        try:
                            with open(path, "r", encoding="utf-8") as f:
                                test_files_content[path] = f.read()
                        except Exception as e:
                            print(f"Warning: Could not read {path}: {e}")

    missing_tests = []
    covered_tests = []

    for mod in modules:
        details = []
        has_test = False

        # Check A: Inline tests or submodule tests.rs
        try:
            with open(mod["file"], "r", encoding="utf-8") as f:
                content = f.read()
                sub_test_path = os.path.join(MODULES_DIR, mod["name"], "tests.rs")
                if (
                    "#[test]" in content
                    or "#[tokio::test]" in content
                    or ("mod tests;" in content and os.path.exists(sub_test_path))
                ):
                    has_test = True
                    details.append("Inline tests found")
        except Exception as e:
            print(f"Error reading module {mod['name']}: {e}")

        # Check B: Integration tests
        # Heuristic: Check if module name (snake) or StructName is in any test file
        # Also check if test filename contains module name

        matches = []
        for path, content in test_files_content.items():
            filename = os.path.basename(path)
            # Check 1: Filename match
            if mod["name"] in filename:
                matches.append(filename)

            # Check 2: Content match (Struct usage)
            # We look for "use.*<StructName>" or "<StructName>::new" or just "<StructName>"
            # Also just the module name simple search
            elif mod["struct"] in content:
                matches.append(filename + " (struct usage)")
            elif f"modules::{mod['name']}" in content:
                matches.append(filename + " (module import)")

        if matches:
            has_test = True
            details.append(
                f"Integration tests: {', '.join(matches[:3])}"
                + ("..." if len(matches) > 3 else "")
            )

        if has_test:
            covered_tests.append(f"{mod['name']}: {'; '.join(details)}")
        else:
            missing_tests.append(mod["name"])

    # 3. Report
    print("\n--- Coverage Report ---")
    for line in sorted(covered_tests):
        print(f"[x] {line}")

    if missing_tests:
        print("\n--- Missing Tests ---")
        for name in sorted(missing_tests):
            print(f"[ ] {name}")
        print(f"\nSummary: {len(missing_tests)} modules are missing tests.")
        sys.exit(1)
    else:
        print("\nAll modules appear to have tests!")
        sys.exit(0)


if __name__ == "__main__":
    main()
