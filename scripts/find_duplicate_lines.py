#!/usr/bin/env python3
import os
import sys
import argparse


def is_text_file(filepath):
    """Check if a file is text by trying to read it as UTF-8."""
    # Skip obvious binary extensions
    if filepath.endswith(
        (
            ".png",
            ".jpg",
            ".jpeg",
            ".gif",
            ".ico",
            ".webp",
            ".pdf",
            ".zip",
            ".tar",
            ".gz",
            ".br",
            ".pyc",
            ".exe",
            ".dll",
            ".so",
            ".dylib",
            ".bin",
        )
    ):
        return False

    try:
        with open(filepath, "r", encoding="utf-8") as f:
            f.read(4000)  # Read a chunk
        return True
    except (UnicodeDecodeError, IOError):
        return False


def check_file(filepath, include_empty):
    try:
        with open(filepath, "r", encoding="utf-8") as f:
            lines = f.readlines()
    except Exception:
        return

    for i in range(len(lines) - 1):
        # Keep original content for comparison to be strict about "identical content"
        # But we strip newline characters from the end for the check,
        # because readlines keeps \n and the last line might not have it.
        # However, checking equality including \n is arguably more correct for "identical".
        # But commonly we just care about the visible content.
        # Let's stick to strict equality of the string returned by readlines?
        # If one has \n and the other doesn't (EOF), they are different.
        # But usually we want to find source code copy-pastes.

        line1 = lines[i]
        line2 = lines[i + 1]

        if line1 == line2:
            stripped = line1.strip()
            if not include_empty and not stripped:
                continue

            print(f"{filepath}:{i+1}: {stripped}")


def main():
    parser = argparse.ArgumentParser(
        description="Find lines that are identical to the following line."
    )
    parser.add_argument(
        "paths",
        nargs="*",
        default=["src", "tests"],
        help="Paths to scan (files or directories)",
    )
    parser.add_argument(
        "--include-empty",
        action="store_true",
        help="Report duplicate empty or whitespace-only lines",
    )
    args = parser.parse_args()

    ignored_dirs = {
        ".git",
        "target",
        "node_modules",
        "__pycache__",
        ".gemini",
        ".agent",
        ".idea",
        ".vscode",
    }

    for path in args.paths:
        if os.path.isfile(path):
            check_file(path, args.include_empty)
        elif os.path.isdir(path):
            for root, dirs, files in os.walk(path):
                # Modify dirs in-place to skip ignored
                dirs[:] = [
                    d for d in dirs if d not in ignored_dirs and not d.startswith(".")
                ]

                for file in files:
                    if file.startswith("."):
                        continue

                    filepath = os.path.join(root, file)
                    if is_text_file(filepath):
                        check_file(filepath, args.include_empty)


if __name__ == "__main__":
    main()
