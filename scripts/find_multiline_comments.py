#!/usr/bin/env python3
import os
import sys
import argparse


def is_comment_line(line):
    stripped = line.strip()
    return (
        stripped.startswith("//")
        and not stripped.startswith("///")
        and not stripped.startswith("//!")
    )


def scan_file(filepath, min_lines=3, show_preview=True):
    try:
        with open(filepath, "r", encoding="utf-8") as f:
            lines = f.readlines()
    except Exception as e:
        print(f"Error reading {filepath}: {e}", file=sys.stderr)
        return

    consecutive_count = 0
    start_line_idx = -1

    # We append a dummy non-comment line to force check at the end
    lines.append("")

    found_blocks = []

    for idx, line in enumerate(lines):
        if is_comment_line(line):
            if consecutive_count == 0:
                start_line_idx = idx
            consecutive_count += 1
        else:
            if consecutive_count >= min_lines:
                # Found a block
                found_blocks.append(
                    {
                        "start_line": start_line_idx + 1,
                        "count": consecutive_count,
                        "preview": lines[start_line_idx].strip(),
                    }
                )
            consecutive_count = 0
            start_line_idx = -1

    if found_blocks:
        for block in found_blocks:
            if show_preview:
                print(
                    f"{filepath}:{block['start_line']} ({block['count']} lines): {block['preview']}"
                )
            else:
                print(f"{filepath}:{block['start_line']} ({block['count']} lines)")


def main():
    parser = argparse.ArgumentParser(
        description="Find multiline comments in Rust files."
    )
    parser.add_argument(
        "path", nargs="?", default="./crates", help="File or directory to scan"
    )
    parser.add_argument(
        "min_lines_arg",
        nargs="?",
        type=int,
        help="Optional minimum lines (legacy positional argument)",
    )
    parser.add_argument(
        "-n",
        "--min-lines",
        type=int,
        default=3,
        help="Minimum number of consecutive comment lines (default: 3)",
    )
    parser.add_argument(
        "-p",
        "--preview",
        action="store_true",
        help="Show the first line of the comment block",
    )

    args = parser.parse_args()

    target_path = args.path
    min_lines = args.min_lines
    show_preview = args.preview

    # Handle legacy positional min_lines if specifically provided
    if args.min_lines_arg is not None:
        min_lines = args.min_lines_arg

    # Check if 'path' is actually a number (e.g. "./script.py 4")
    # In this case, target_path becomes "4", and we assume default path "./src"
    # UNLESS strict path existence check fails later, but let's handle the "4" case explicitly.
    if target_path.isdigit():
        # User likely ran: ./script.py 4
        # So path is actually implicit "./src", and the first arg is min_lines
        min_lines = int(target_path)
        target_path = "./src"

        # However, if args.min_lines_arg was ALSO provided, e.g. "./script.py 4 5"
        # Then target_path="4" (implicit src?), min_lines_arg=5 ?
        # That's ambiguous. Let's assume standard usage:
        # [path] [min_lines]
        # OR [min_lines] (implicit path=./src)

        # If there's a second positional arg, the first one IS the path even if it looks like a number?
        # e.g. "./script.py 123 4" -> path="123" (could be a folder), min_lines=4
        if args.min_lines_arg is not None:
            # We have 2 positional args. First one matches 'path', second 'min_lines_arg'.
            # Restore target_path back to the string value (it's already a string in args.path)
            target_path = args.path
            min_lines = args.min_lines_arg
        else:
            # Only 1 positional arg and it is a digit. Treat as min_lines for ./src
            pass

    if os.path.isfile(target_path):
        scan_file(target_path, min_lines, show_preview)
    elif os.path.isdir(target_path):
        for root, dirs, files in os.walk(target_path):
            for name in files:
                if name.endswith(".rs"):
                    filepath = os.path.join(root, name)
                    scan_file(filepath, min_lines, show_preview)
    else:
        print(f"Error: Path '{target_path}' not found.", file=sys.stderr)
        sys.exit(1)


if __name__ == "__main__":
    main()
