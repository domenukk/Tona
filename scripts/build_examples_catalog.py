#!/usr/bin/env python3
"""Generate `tona/assets/examples_catalog.json` containing every playable `.tona` example
and its transitively imported companion `.tona` library/movement files.

This allows Tondaw (Web PWA, `tona-server`, Desktop, and Android) to browse, search,
load, compile, and play every repository example offline with zero host filesystem access.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Final

REPO_ROOT: Final[Path] = Path(__file__).resolve().parent.parent
DEFAULT_OUTPUT_PATH: Final[Path] = (
    REPO_ROOT / "tona" / "assets" / "examples_catalog.json"
)
EXAMPLES_DIR: Final[Path] = REPO_ROOT / "examples"
CRATE_EXAMPLES_DIR: Final[Path] = REPO_ROOT / "crates" / "tonalang" / "examples"

LIBRARY_ONLY_PREFIXES: Final[tuple[str, ...]] = (
    "examples/lib/",
    "examples/prometheus_lattice/lib/",
)
LIBRARY_ONLY_FILES: Final[frozenset[str]] = frozenset(
    {
        "examples/visuals/viz_library.tona",
    }
)
STDLIB_IMPORT_PREFIX: Final[str] = "stdlib/"
DEFAULT_BPM: Final[float] = 120.0

USE_IMPORT_RE: Final[re.Pattern[str]] = re.compile(r'^\s*use\s+"([^"]+)"', re.MULTILINE)
BPM_HEADER_RE: Final[re.Pattern[str]] = re.compile(
    r"^\s*(?:bpm|tempo)\s*:\s*([0-9]+(?:\.[0-9]+)?)",
    re.MULTILINE | re.IGNORECASE,
)
README_TABLE_ROW_RE: Final[re.Pattern[str]] = re.compile(
    r"^\|\s*\[`([^`]+)`\]\(([^)]+)\)\s*\|\s*([^|]+?)\s*\|\s*([0-9]+(?:\.[0-9]+)?)\s*\|\s*([^|]+?)\s*\|\s*([^|]+?)\s*\|$"
)

CATEGORY_EXAMPLES: Final[str] = "Examples"
CATEGORY_VISUALS: Final[str] = "Visuals"
CATEGORY_SUITE: Final[str] = "Suite"


def _parse_readme_metadata(readme_path: Path) -> dict[str, dict[str, str]]:
    """Extracts filename -> {genre, bpm, description} from a Markdown table README."""
    meta: dict[str, dict[str, str]] = {}
    if not readme_path.is_file():
        return meta
    for line in readme_path.read_text(encoding="utf-8").splitlines():
        match = README_TABLE_ROW_RE.match(line.strip())
        if not match:
            continue
        raw_name = Path(match.group(1)).name
        genre = match.group(3).strip()
        bpm = match.group(4).strip()
        desc = match.group(6).strip()
        meta[raw_name] = {
            "genre": genre,
            "bpm": bpm,
            "description": desc,
        }
    return meta


def _humanize_title(stem: str) -> str:
    """Converts a snake_case example file stem into a clean display title."""
    acronyms = {
        "dnb": "DnB",
        "edm": "EDM",
        "fm": "FM",
        "hx8": "HX8",
        "idm": "IDM",
        "jpop": "J-Pop",
        "lofi": "Lo-Fi",
        "sdf": "SDF",
        "svs": "SVS",
        "uk": "UK",
        "viz": "Visual",
        "wab": "WAB",
    }
    words = [w for w in stem.replace("-", "_").split("_") if w]
    out: list[str] = []
    for idx, word in enumerate(words):
        if idx == 0 and word.isdigit():
            out.append(word)
            continue
        low = word.lower()
        if low in acronyms:
            out.append(acronyms[low])
        elif word.startswith("0x"):
            out.append(word)
        else:
            out.append(word[:1].upper() + word[1:])
    return " ".join(out)


def _extract_doc_description(source: str, fallback: str) -> str:
    """Extracts the first meaningful top-of-file comment sentence."""
    for raw_line in source.splitlines()[:18]:
        stripped = raw_line.strip()
        if not stripped:
            continue
        if not stripped.startswith("//"):
            break
        text = stripped.lstrip("/").strip()
        if not text or set(text) <= {"=", "-", "*", "~", " "}:
            continue
        if len(text) >= 12:
            return text[:180]
    return fallback


def _extract_bpm(source: str, fallback: float) -> float:
    match = BPM_HEADER_RE.search(source)
    if match:
        try:
            val = float(match.group(1))
            if 20.0 <= val <= 320.0:
                return val
        except ValueError:
            pass
    return fallback


def _resolve_disk_import(source_file: Path, raw_import: str) -> Path | None:
    """Resolves a relative `use "..."` path against `source_file`'s directory or `examples/`."""
    rel = Path(raw_import.replace("\\", "/"))
    if rel.is_absolute():
        return None
    candidates = [
        source_file.parent / rel,
        EXAMPLES_DIR / rel,
        source_file.parent.parent / rel,
    ]
    for cand in candidates:
        resolved = cand.resolve()
        try:
            resolved.relative_to(REPO_ROOT)
        except ValueError:
            continue
        if resolved.is_file():
            return resolved
    return None


def _collect_workspace_files(entry_file: Path) -> dict[str, str]:
    """Recursively collects all non-stdlib companion `.tona` files imported by `entry_file`."""
    entry_dir = entry_file.parent.resolve()
    collected: dict[str, str] = {}
    visited_disk: set[Path] = {entry_file.resolve()}

    def walk(cur_file: Path) -> None:
        text = cur_file.read_text(encoding="utf-8")
        for raw_import in USE_IMPORT_RE.findall(text):
            if raw_import.startswith(STDLIB_IMPORT_PREFIX):
                continue
            target = _resolve_disk_import(cur_file, raw_import)
            if target is None:
                continue
            clean_import = raw_import.strip().replace("\\", "/")
            # Compute key relative to entry_dir when inside entry_dir; otherwise keep clean key
            # (or relative to EXAMPLES_DIR for `visuals/viz_library.tona`).
            key: str
            try:
                key = target.relative_to(entry_dir).as_posix()
            except ValueError:
                try:
                    ex_rel = target.relative_to(EXAMPLES_DIR.resolve()).as_posix()
                    key = clean_import if clean_import.startswith("../") else ex_rel
                except ValueError:
                    key = clean_import
            content = target.read_text(encoding="utf-8")
            collected[key] = content
            # Also store exact import spelling when nested under `../` and called from root.
            if (
                cur_file == entry_file
                and clean_import != key
                and not clean_import.startswith("/")
            ):
                collected[clean_import] = content
            if target not in visited_disk:
                visited_disk.add(target)
                walk(target)

    walk(entry_file)
    return dict(sorted(collected.items()))


def _classify_example(
    rel_posix: str, readme_entry: dict[str, str] | None
) -> tuple[str, str]:
    """Returns `(category, genre)` for a discovered example path."""
    if rel_posix.startswith("examples/visuals/"):
        return CATEGORY_VISUALS, (
            readme_entry["genre"] if readme_entry else "GPU Visuals"
        )
    if rel_posix.startswith("examples/prometheus_lattice/"):
        return CATEGORY_SUITE, (
            readme_entry["genre"] if readme_entry else "Prometheus Lattice"
        )
    if readme_entry and readme_entry.get("genre"):
        return CATEGORY_EXAMPLES, readme_entry["genre"]
    return CATEGORY_EXAMPLES, "Composition"


def _discover_playable_examples() -> list[Path]:
    discovered: list[Path] = []
    for base in (EXAMPLES_DIR, CRATE_EXAMPLES_DIR):
        if not base.is_dir():
            continue
        for path in sorted(base.rglob("*.tona")):
            rel_posix = path.relative_to(REPO_ROOT).as_posix()
            if rel_posix in LIBRARY_ONLY_FILES or any(
                rel_posix.startswith(prefix) for prefix in LIBRARY_ONLY_PREFIXES
            ):
                continue
            discovered.append(path)
    return discovered


def build_catalog() -> tuple[list[dict[str, object]], dict[str, str]]:
    readme_meta = _parse_readme_metadata(EXAMPLES_DIR / "README.md")
    examples = _discover_playable_examples()
    entries: list[dict[str, object]] = []
    shared_files: dict[str, str] = {}
    content_to_shared_id: dict[str, str] = {}
    seen_ids: set[str] = set()

    for file_path in examples:
        rel_posix = file_path.relative_to(REPO_ROOT).as_posix()
        source = file_path.read_text(encoding="utf-8")
        meta = readme_meta.get(file_path.name)
        category, genre = _classify_example(rel_posix, meta)
        fallback_bpm = float(meta["bpm"]) if (meta and meta.get("bpm")) else DEFAULT_BPM
        bpm = _extract_bpm(source, fallback_bpm)
        stem = file_path.stem
        base_id = f"example_{re.sub(r'[^a-z0-9]+', '_', stem.lower()).strip('_')}"
        item_id = base_id
        suffix = 2
        while item_id in seen_ids:
            item_id = f"{base_id}_{suffix}"
            suffix += 1
        seen_ids.add(item_id)

        title = _humanize_title(stem)
        if rel_posix.startswith("examples/prometheus_lattice/movements/"):
            title = f"Prometheus Lattice {title}"
        elif rel_posix.startswith("examples/visuals/"):
            title = f"Visual {title}"

        description = (
            meta["description"]
            if (meta and meta.get("description"))
            else _extract_doc_description(source, f"Tona example from {rel_posix}")
        )
        workspace_files = _collect_workspace_files(file_path)
        workspace_file_refs: dict[str, str] = {}
        for import_key, content in workspace_files.items():
            shared_id = content_to_shared_id.get(content)
            if shared_id is None:
                shared_id = f"f{len(shared_files)}"
                content_to_shared_id[content] = shared_id
                shared_files[shared_id] = content
            workspace_file_refs[import_key] = shared_id

        entry: dict[str, object] = {
            "id": item_id,
            "name": title,
            "genre": genre,
            "category": category,
            "bpm": bpm,
            "description": description,
            "rel_path": rel_posix,
            "code": source,
        }
        if workspace_file_refs:
            entry["workspace_file_refs"] = workspace_file_refs
        entries.append(entry)

    return entries, shared_files


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--output",
        type=Path,
        default=DEFAULT_OUTPUT_PATH,
        help=f"Output catalog JSON path (default: {DEFAULT_OUTPUT_PATH})",
    )
    parser.add_argument(
        "--check",
        action="store_true",
        help="Verify the existing catalog matches freshly generated output without writing.",
    )
    args = parser.parse_args(argv)
    entries, shared_files = build_catalog()
    payload = {
        "schema_version": 1,
        "count": len(entries),
        "shared_files": shared_files,
        "examples": entries,
    }
    encoded = json.dumps(payload, ensure_ascii=False, separators=(",", ":")) + "\n"
    if args.check:
        if not args.output.is_file():
            print(
                f"Missing generated examples catalog: {args.output}. "
                "Run `python3 -B scripts/build_examples_catalog.py` to generate it.",
                file=sys.stderr,
            )
            return 1
        existing = args.output.read_text(encoding="utf-8")
        if existing != encoded:
            print(
                f"Examples catalog out of date: {args.output} "
                f"(expected {len(entries)} examples / {len(encoded.encode('utf-8'))} B, "
                f"found {len(existing.encode('utf-8'))} B). "
                "Run `python3 -B scripts/build_examples_catalog.py` to regenerate.",
                file=sys.stderr,
            )
            return 1
        print(f"Examples catalog up to date ({len(entries)} playable examples).")
        return 0
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(encoded, encoding="utf-8")
    multi_file = sum(1 for e in entries if "workspace_file_refs" in e)
    print(
        f"Wrote {len(entries)} playable examples ({multi_file} multi-file, "
        f"{len(shared_files)} shared companion files, "
        f"{len(encoded.encode('utf-8')) / 1024:.1f} KiB) to {args.output}"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
