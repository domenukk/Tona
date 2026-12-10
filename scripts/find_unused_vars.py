#!/usr/bin/env python3
import os
import re
import sys


def find_unused_vars(src_dir):
    # Regex to find identifiers starting with _
    # checks for word boundary \b then _ followed by word chars
    # We want to catch things like `_Foo`, `_bar`
    # We ignore just `_` (standalone) as it is a valid placeholder/wildcard.
    # The regex `\b(_[a-zA-Z0-9_]+)\b` enforces at least one char after `_`.

    # Ignore standalone `_` and struct field projections (`.__field0` from bindgen).
    pattern = re.compile(r"(?<!\.)\b(_[a-zA-Z0-9_]+)\b")
    string_lit_re = re.compile(r'b?r(#*)"[\s\S]*?"\1|b?"(?:\\.|[^"\\])*"')

    hits = []

    for root, dirs, files in os.walk(src_dir):
        for file in files:
            if file.endswith(".rs"):
                path = os.path.join(root, file)
                try:
                    with open(path, "r", encoding="utf-8") as f:
                        lines = f.readlines()
                        for i, line in enumerate(lines):
                            stripped = line.strip()
                            if stripped.startswith("//"):
                                continue
                            code_only = line.split("//", 1)[0]
                            scrubbed = string_lit_re.sub('""', code_only)

                            matches = pattern.findall(scrubbed)
                            for match in matches:
                                hits.append((path, i + 1, match, line.strip()))
                except OSError as e:
                    print(f"Error reading {path}: {e}", file=sys.stderr)
                    sys.exit(1)

    return hits


if __name__ == "__main__":
    src = os.path.join(os.getcwd(), "crates")

    for arg in sys.argv[1:]:
        if arg != "--fix":
            src = arg

    if not os.path.exists(src):
        print(f"Directory not found: {src}", file=sys.stderr)
        sys.exit(1)

    results = find_unused_vars(src)
    if results:
        print(
            f"Found {len(results)} occurrences of unused/ignored variables (starting with _):"
        )
        for path, line_num, var, _ in results:
            print(f"{path}:{line_num}: {var}")
        sys.exit(1)
    else:
        print("No unused variables found.")
