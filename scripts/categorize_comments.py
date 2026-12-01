import os
import sys


def is_comment_line(line):
    stripped = line.strip()
    return (
        stripped.startswith("//")
        and not stripped.startswith("///")
        and not stripped.startswith("//!")
    )


def scan_file(filepath, min_lines=3):
    try:
        with open(filepath, "r", encoding="utf-8") as f:
            lines = f.readlines()
    except Exception as e:
        return

    consecutive_count = 0
    start_line_idx = -1
    blocks = []

    for idx, line in enumerate(lines):
        if is_comment_line(line):
            if consecutive_count == 0:
                start_line_idx = idx
            consecutive_count += 1
        else:
            if consecutive_count >= min_lines:
                blocks.append((start_line_idx, consecutive_count))
            consecutive_count = 0
            start_line_idx = -1

    if consecutive_count >= min_lines:
        blocks.append((start_line_idx, consecutive_count))

    for start, count in blocks:
        print(f"=== {filepath}:{start+1} ({count} lines) ===")
        for i in range(start, start + count):
            print(lines[i].rstrip())

        # also print the next line to see what it documents
        next_line = ""
        for i in range(start + count, len(lines)):
            if lines[i].strip():
                next_line = lines[i].strip()
                break
        print(f"NEXT LINE: {next_line}")
        print()


for root, dirs, files in os.walk("./crates"):
    for name in files:
        if name.endswith(".rs"):
            scan_file(os.path.join(root, name))
