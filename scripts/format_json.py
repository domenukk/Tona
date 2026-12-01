import json
import glob
import os
import sys


def format_file(filepath):
    try:
        with open(filepath, "r", encoding="utf-8") as f:
            data = json.load(f)

        with open(filepath, "w", encoding="utf-8") as f:
            json.dump(data, f, indent=2, sort_keys=True)
            f.write("\n")  # Add newline at end of file
        print(f"Formatted {filepath}")
    except (OSError, ValueError) as e:
        print(f"Error formatting {filepath}: {e}", file=sys.stderr)
        sys.exit(1)


def main():
    # Find all json files in assets/presets
    # We could make this an argument, but for now specific to presets as requested
    base_dir = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    presets_dir = os.path.join(base_dir, "assets", "presets")

    files = glob.glob(os.path.join(presets_dir, "*.json"))
    if not files:
        print(f"No JSON files found in {presets_dir}")
        return

    for f in files:
        format_file(f)


if __name__ == "__main__":
    main()
