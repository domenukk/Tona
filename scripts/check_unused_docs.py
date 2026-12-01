#!/usr/bin/env python3
import os
import sys
import glob

# Known module name / documentation aliases
ALIASES = {
    "euclidean_sequencer": "euclidean",
    "wavefield_synthesis": "wfs",
    "vibrato": "mod_effect",
}


def check_unused_docs():
    docs_dir = "docs/modules"
    src_dir = "crates/tonarack/src/modules"
    audio_engine_dir = "crates/tonband/src/modules"

    unused_docs = []

    # 1. Get all markdown files in docs/modules
    doc_files = glob.glob(os.path.join(docs_dir, "*.md"))

    for doc in doc_files:
        basename = os.path.splitext(os.path.basename(doc))[0]

        # Check aliases
        target_name = ALIASES.get(basename, basename)

        # 2. Check if a corresponding .rs file or module directory exists
        src_path = os.path.join(src_dir, f"{target_name}.rs")
        audio_engine_path = os.path.join(audio_engine_dir, f"{target_name}.rs")
        src_dir_path = os.path.join(src_dir, target_name)
        audio_engine_dir_path = os.path.join(audio_engine_dir, target_name)

        if (
            not os.path.exists(src_path)
            and not os.path.exists(audio_engine_path)
            and not os.path.isdir(src_dir_path)
            and not os.path.isdir(audio_engine_dir_path)
        ):
            # 3. If file doesn't exist, it might be heavily aliased or just documented without a direct 1:1 file mapping.
            # Let's search inside *.rs files in crates/ for the doc reference.
            found_ref = False

            search_strs = [
                f"docs/modules/{basename}.md",
                f"{basename}.md",
            ]

            for root, _, files in os.walk("crates"):
                for f in files:
                    if f.endswith(".rs"):
                        with open(os.path.join(root, f), "r", encoding="utf-8") as file:
                            c = file.read()
                            if any(s in c for s in search_strs):
                                found_ref = True
                                break
                if found_ref:
                    break

            if not found_ref:
                unused_docs.append(doc)
                print(f"Error: Found unused documentation file: {doc}")

    if len(unused_docs) > 0:
        sys.exit(1)
    else:
        print("All module documentation files appear to be used.")
        sys.exit(0)


if __name__ == "__main__":
    check_unused_docs()
