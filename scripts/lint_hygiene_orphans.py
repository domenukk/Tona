#!/usr/bin/env python3
"""Orphan `.rs` and `.dart` file detector for workspace crates and `tona/lib`.

Verifies that:
1. Every non-root `.rs` file under `crates/*/src/**`, `crates/*/tests/**`,
   `crates/*/examples/**`, and `crates/*/benches/**` is transitively reachable
   via `mod <name>;` declarations from a Cargo target root (`src/lib.rs`,
   `src/main.rs`, `src/bin/*.rs`, `src/bin/*/main.rs`, `tests/*.rs`,
   `tests/*/main.rs`, etc.), excluding fixture directories (`tests/assets/**`),
   `trybuild` UI test fixtures, and build/vendor directories.
2. Every `.dart` file under `tona/lib/**` is transitively reachable via
   `import`, `export`, or `part` directives (including conditional
   `if (dart.library.*) '...'` clauses) starting from `tona/lib/main.dart`.
"""

from __future__ import annotations

import os
import re
import shutil
import sys
import tomllib
from pathlib import Path

SKIP_DIRS = frozenset(
    {"target", "third_party", ".git", "node_modules", "build", ".dart_tool"}
)

MOD_TOKEN_RE = re.compile(r"\bmod\s+(?:r#)?([A-Za-z_][A-Za-z0-9_]*)\s*([;{])|[{}]")
TRYBUILD_RE = re.compile(r'\.\s*(?:pass|compile_fail)\s*\(\s*"([^"]+\.rs)"\s*\)')


def _is_ident_char(ch: str) -> bool:
    return ch.isalnum() or ch == "_"


def strip_rust_comments(src: str, *, strip_strings: bool) -> str:
    """Strip Rust `//` and nested `/* ... */` comments (and optionally string literals)."""
    out: list[str] = []
    i = 0
    n = len(src)
    while i < n:
        c = src[i]
        # Line comment
        if c == "/" and i + 1 < n and src[i + 1] == "/":
            i += 2
            while i < n and src[i] != "\n":
                i += 1
            continue
        # Nested block comment
        if c == "/" and i + 1 < n and src[i + 1] == "*":
            depth = 1
            i += 2
            while i < n and depth > 0:
                if src[i] == "/" and i + 1 < n and src[i + 1] == "*":
                    depth += 1
                    i += 2
                elif src[i] == "*" and i + 1 < n and src[i + 1] == "/":
                    depth -= 1
                    i += 2
                else:
                    if src[i] == "\n":
                        out.append("\n")
                    i += 1
            out.append(" ")
            continue
        # Byte character literal b'...'
        if (
            c == "b"
            and (i == 0 or not _is_ident_char(src[i - 1]))
            and i + 2 < n
            and src[i + 1] == "'"
        ):
            end = _consume_char_literal(src, i + 1)
            if end is not None:
                out.append("   ")
                i = end
                continue
        # Raw string literal r"...", r#"..."#, br#"..."#, cr#"..."#
        if c in ("r", "b", "c") and (i == 0 or not _is_ident_char(src[i - 1])):
            prefix_len = 2 if src[i : i + 2] in ("br", "cr") else (1 if c == "r" else 0)
            if prefix_len > 0:
                j = i + prefix_len
                hashes = 0
                while j < n and src[j] == "#":
                    hashes += 1
                    j += 1
                if j < n and src[j] == '"':
                    closing = '"' + ("#" * hashes)
                    end = src.find(closing, j + 1)
                    end_idx = n if end == -1 else end + len(closing)
                    segment = src[i:end_idx]
                    if strip_strings:
                        out.append('""' + ("\n" * segment.count("\n")))
                    else:
                        out.append(segment)
                    i = end_idx
                    continue
        # Standard string literal "..."
        if c == '"':
            j = i + 1
            newlines = 0
            while j < n:
                if src[j] == "\\":
                    if j + 1 < n and src[j + 1] == "\n":
                        newlines += 1
                    j += 2
                elif src[j] == '"':
                    j += 1
                    break
                else:
                    if src[j] == "\n":
                        newlines += 1
                    j += 1
            if strip_strings:
                out.append('""' + ("\n" * newlines))
            else:
                out.append(src[i:j])
            i = j
            continue
        # Character literal '...' (without mistaking lifetimes 'a for char literals)
        if c == "'":
            end = _consume_char_literal(src, i)
            if end is not None:
                out.append(" ")
                i = end
                continue
        out.append(c)
        i += 1
    return "".join(out)


def _consume_char_literal(src: str, quote_idx: int) -> int | None:
    """If `src[quote_idx]` starts a Rust char literal, return index past closing `'`."""
    n = len(src)
    if quote_idx + 2 >= n:
        return None
    nxt = src[quote_idx + 1]
    if nxt == "\\":
        j = quote_idx + 2
        while j < n and src[j] != "\n" and j - quote_idx <= 14:
            if src[j] == "'":
                return j + 1
            j += 1
        return None
    if nxt != "'" and nxt != "\n" and src[quote_idx + 2] == "'":
        return quote_idx + 3
    return None


def _extract_child_mod_candidates(clean_src: str, base_dir: Path) -> list[Path]:
    """Return candidate file paths for every `mod <ident>;` declaration in `clean_src`."""
    stack: list[str | None] = []
    candidates: list[Path] = []
    for match in MOD_TOKEN_RE.finditer(clean_src):
        tok = match.group(0)
        ident = match.group(1)
        delim = match.group(2)
        if ident is not None:
            sub_parts = [seg for seg in stack if seg is not None]
            cur_dir = base_dir.joinpath(*sub_parts) if sub_parts else base_dir
            if delim == ";":
                candidates.append(cur_dir / f"{ident}.rs")
                candidates.append(cur_dir / ident / "mod.rs")
            else:
                stack.append(ident)
        elif tok == "{":
            stack.append(None)
        elif tok == "}":
            if stack:
                stack.pop()
    return candidates


def _collect_crate_rs_files(crate_dir: Path) -> set[Path]:
    rs_files: set[Path] = set()
    for cur_root, dirnames, filenames in os.walk(crate_dir):
        dirnames[:] = [d for d in sorted(dirnames) if d not in SKIP_DIRS]
        cur_path = Path(cur_root)
        for fname in filenames:
            if fname.endswith(".rs"):
                rs_files.add((cur_path / fname).resolve())
    return rs_files


def _discover_cargo_roots(crate_dir: Path, rs_files: set[Path]) -> set[Path]:
    roots: set[Path] = set()
    for p in rs_files:
        parts = p.relative_to(crate_dir).parts
        if parts in (("build.rs",), ("src", "lib.rs"), ("src", "main.rs")):
            roots.add(p)
        elif len(parts) == 3 and parts[0] == "src" and parts[1] == "bin":
            roots.add(p)
        elif (
            len(parts) == 4
            and parts[0] == "src"
            and parts[1] == "bin"
            and parts[3] == "main.rs"
        ):
            roots.add(p)
        elif len(parts) == 2 and parts[0] in ("tests", "examples", "benches"):
            roots.add(p)
        elif (
            len(parts) == 3
            and parts[0] in ("tests", "examples", "benches")
            and parts[2] == "main.rs"
        ):
            roots.add(p)

    manifest_path = crate_dir / "Cargo.toml"
    if manifest_path.is_file():
        manifest = tomllib.loads(manifest_path.read_text(encoding="utf-8"))
        lib_cfg = manifest.get("lib")
        if isinstance(lib_cfg, dict) and isinstance(lib_cfg.get("path"), str):
            cand = (crate_dir / lib_cfg["path"]).resolve()
            if cand in rs_files:
                roots.add(cand)
        for section in ("bin", "test", "example", "bench"):
            entries = manifest.get(section, [])
            if isinstance(entries, list):
                for entry in entries:
                    if isinstance(entry, dict) and isinstance(entry.get("path"), str):
                        cand = (crate_dir / entry["path"]).resolve()
                        if cand in rs_files:
                            roots.add(cand)
    return roots


def _find_crate_orphans(crate_dir: Path) -> list[Path]:
    """Return sorted absolute paths of all unreferenced `.rs` files in a single crate."""
    orphans: list[Path] = []
    if not crate_dir.is_dir() or crate_dir.name in SKIP_DIRS:
        return orphans
    if not (crate_dir / "Cargo.toml").is_file():
        return orphans

    crate_resolved = crate_dir.resolve()
    rs_files = _collect_crate_rs_files(crate_resolved)
    roots = _discover_cargo_roots(crate_resolved, rs_files)

    reachable: set[Path] = set(roots)
    trybuild_fixtures: set[Path] = set()
    queue = sorted(roots)

    while queue:
        current = queue.pop()
        raw_src = current.read_text(encoding="utf-8", errors="replace")
        uncommented_with_strings = strip_rust_comments(raw_src, strip_strings=False)
        for tb_match in TRYBUILD_RE.finditer(uncommented_with_strings):
            fixture = (crate_resolved / tb_match.group(1)).resolve()
            if fixture in rs_files:
                trybuild_fixtures.add(fixture)

        clean_code = strip_rust_comments(raw_src, strip_strings=True)
        is_root_or_mod_rs = (current in roots) or (current.name == "mod.rs")
        base_dir = (
            current.parent if is_root_or_mod_rs else (current.parent / current.stem)
        )

        for cand in _extract_child_mod_candidates(clean_code, base_dir):
            cand_resolved = cand.resolve()
            if cand_resolved in rs_files and cand_resolved not in reachable:
                reachable.add(cand_resolved)
                queue.append(cand_resolved)

    for rs_path in sorted(rs_files):
        rel_parts = rs_path.relative_to(crate_resolved).parts
        if not rel_parts or rel_parts[0] not in (
            "src",
            "tests",
            "examples",
            "benches",
        ):
            continue
        if len(rel_parts) >= 2 and rel_parts[0] == "tests" and rel_parts[1] == "assets":
            continue
        if rs_path not in reachable and rs_path not in trybuild_fixtures:
            orphans.append(rs_path)

    return orphans


def find_orphan_rs_files(crates_root: Path) -> list[Path]:
    """Return sorted absolute paths of all unreferenced `.rs` files across `crates/*/`."""
    orphans: list[Path] = []
    if not crates_root.is_dir():
        return orphans

    for crate_dir in sorted(crates_root.iterdir()):
        orphans.extend(_find_crate_orphans(crate_dir))

    return orphans


def run_orphan_rs_check(repo_root: Path | None = None) -> bool:
    """Run workspace-wide orphan `.rs` check. Returns True on failure, False when clean."""
    print("=== Rust: unreferenced / orphan .rs modules ===")
    root = (repo_root or Path(__file__).resolve().parent.parent).resolve()
    orphans = find_orphan_rs_files(root / "crates")
    orphans.extend(find_orphan_rs_files(root / "tools"))
    orphans.extend(_find_crate_orphans(root / "firmware"))
    orphans.extend(_find_crate_orphans(root / "fuzz"))
    if not orphans:
        print("  ✓ clean")
        return False

    for orphan in orphans:
        rel = orphan.relative_to(root)
        print(
            f"  {rel}:1: orphan .rs file is not reachable via `mod <name>;` from any Cargo target root"
        )
    print(
        "^^^ Wire every submodule via `mod <stem>;` in its parent module, or delete dead `.rs` files (AGENTS.md §0.9)."
    )
    return True


def _tokenize_dart(src: str) -> list[tuple[str, str, int, int]]:
    """Tokenize Dart source into `(kind, value, brace_depth, paren_depth)` tuples."""
    tokens: list[tuple[str, str, int, int]] = []
    brace_depth = 0
    paren_depth = 0
    i = 0
    n = len(src)
    while i < n:
        c = src[i]
        if c.isspace():
            i += 1
            continue
        if c == "/" and i + 1 < n and src[i + 1] == "/":
            nl = src.find("\n", i + 2)
            i = n if nl == -1 else nl + 1
            continue
        if c == "/" and i + 1 < n and src[i + 1] == "*":
            end = src.find("*/", i + 2)
            i = n if end == -1 else end + 2
            continue
        raw = False
        if (
            c == "r"
            and i + 1 < n
            and src[i + 1] in ('"', "'")
            and (i == 0 or not _is_ident_char(src[i - 1]))
        ):
            raw = True
            i += 1
            c = src[i]
        if c in ('"', "'"):
            quote = c * 3 if src[i : i + 3] == c * 3 else c
            start_body = i + len(quote)
            j = start_body
            while j < n:
                if not raw and src[j] == "\\":
                    j += 2
                elif src.startswith(quote, j):
                    break
                else:
                    j += 1
            tokens.append(("STR", src[start_body:j], brace_depth, paren_depth))
            i = min(n, j + len(quote))
            continue
        if c.isalpha() or c in ("_", "$"):
            j = i + 1
            while j < n and (_is_ident_char(src[j]) or src[j] == "$"):
                j += 1
            tokens.append(("IDENT", src[i:j], brace_depth, paren_depth))
            i = j
            continue
        if c == "{":
            tokens.append(("SYM", c, brace_depth, paren_depth))
            brace_depth += 1
        elif c == "}":
            brace_depth = max(0, brace_depth - 1)
            tokens.append(("SYM", c, brace_depth, paren_depth))
        elif c == "(":
            tokens.append(("SYM", c, brace_depth, paren_depth))
            paren_depth += 1
        elif c == ")":
            paren_depth = max(0, paren_depth - 1)
            tokens.append(("SYM", c, brace_depth, paren_depth))
        else:
            tokens.append(("SYM", c, brace_depth, paren_depth))
        i += 1
    return tokens


def _extract_dart_directive_uris(src: str) -> list[str]:
    """Return all relative/package URIs from top-level `import`, `export`, and `part` directives."""
    tokens = _tokenize_dart(src)
    uris: list[str] = []
    idx = 0
    total = len(tokens)
    while idx < total:
        kind, val, b_depth, p_depth = tokens[idx]
        if (
            kind == "IDENT"
            and val in ("import", "export", "part")
            and b_depth == 0
            and p_depth == 0
            and idx + 1 < total
        ):
            nxt_kind, nxt_val, nxt_b, nxt_p = tokens[idx + 1]
            if val == "part" and nxt_kind == "IDENT" and nxt_val == "of":
                idx += 2
                continue
            if nxt_kind == "STR" and nxt_b == 0 and nxt_p == 0:
                idx += 1
                while idx < total:
                    tk, tv, tb, tp = tokens[idx]
                    if tk == "SYM" and tv == ";" and tb == 0 and tp == 0:
                        idx += 1
                        break
                    if tk == "STR" and tb == 0 and tp == 0:
                        uris.append(tv)
                    idx += 1
                continue
        idx += 1
    return uris


def _read_pubspec_package_name(pubspec_path: Path) -> str:
    if pubspec_path.is_file():
        for line in pubspec_path.read_text(
            encoding="utf-8", errors="replace"
        ).splitlines():
            m = re.match(r"^\s*name\s*:\s*([A-Za-z0-9_]+)\s*(?:#.*)?$", line)
            if m:
                return m.group(1)
    return "tona"


def find_orphan_dart_files(lib_dir: Path) -> list[Path]:
    """Return sorted absolute paths of `.dart` files in `lib_dir` unreachable from `main.dart`."""
    if not lib_dir.is_dir():
        return []
    lib_resolved = lib_dir.resolve()
    dart_files: set[Path] = set()
    for cur_root, dirnames, filenames in os.walk(lib_resolved):
        dirnames[:] = [d for d in sorted(dirnames) if d not in SKIP_DIRS]
        cur_path = Path(cur_root)
        for fname in filenames:
            if fname.endswith(".dart"):
                dart_files.add((cur_path / fname).resolve())

    entry = (lib_resolved / "main.dart").resolve()
    if entry not in dart_files:
        return sorted(dart_files)

    pkg_prefix = (
        f"package:{_read_pubspec_package_name(lib_resolved.parent / 'pubspec.yaml')}/"
    )
    reachable: set[Path] = {entry}
    queue: list[Path] = [entry]

    while queue:
        current = queue.pop()
        raw_src = current.read_text(encoding="utf-8", errors="replace")
        for uri in _extract_dart_directive_uris(raw_src):
            if uri.startswith("dart:"):
                continue
            if uri.startswith("package:"):
                if not uri.startswith(pkg_prefix):
                    continue
                cand = (lib_resolved / uri[len(pkg_prefix) :]).resolve()
            elif ":" in uri:
                continue
            else:
                cand = (current.parent / uri).resolve()
            if cand in dart_files and cand not in reachable:
                reachable.add(cand)
                queue.append(cand)

    return sorted(dart_files - reachable)


def run_orphan_dart_check(repo_root: Path | None = None) -> bool:
    """Run `tona/lib` orphan `.dart` check. Returns True on failure, False when clean."""
    print("=== Dart: unreferenced / orphan .dart files in tona/lib ===")
    root = (repo_root or Path(__file__).resolve().parent.parent).resolve()
    orphans = find_orphan_dart_files(root / "tona" / "lib")
    if not orphans:
        print("  ✓ clean")
        return False

    for orphan in orphans:
        rel = orphan.relative_to(root)
        print(
            f"  {rel}:1: orphan .dart file is not reachable via `import` / `export` / `part` from tona/lib/main.dart"
        )
    print(
        "^^^ Wire every Dart library/part into `tona/lib/main.dart`'s module graph, or delete dead `.dart` files."
    )
    return True


def run_orphan_rs_self_test(repo_root: Path | None = None) -> int:
    """Gate R self-test verifying clean module trees pass and orphan `.rs` files fail."""
    root = (repo_root or Path(__file__).resolve().parent.parent).resolve()
    scratch = root / "target" / "lint_orphan_selftest"
    shutil.rmtree(scratch, ignore_errors=True)
    try:
        crate = scratch / "crates" / "demo_crate"
        (crate / "src" / "foo").mkdir(parents=True)
        (crate / "src" / "bar").mkdir(parents=True)
        (crate / "src" / "inline_ns").mkdir(parents=True)
        (crate / "src" / "bin" / "multi").mkdir(parents=True)
        (crate / "tests" / "suite").mkdir(parents=True)
        (crate / "tests" / "assets").mkdir(parents=True)
        (crate / "target" / "debug").mkdir(parents=True)

        (crate / "Cargo.toml").write_text(
            '[package]\nname = "demo_crate"\nversion = "0.1.0"\nedition = "2024"\n',
            encoding="utf-8",
        )
        (crate / "src" / "lib.rs").write_text(
            "pub mod foo;\nmod bar;\npub mod inline_ns { mod nested; }\n",
            encoding="utf-8",
        )
        (crate / "src" / "foo.rs").write_text("pub mod sub;\n", encoding="utf-8")
        (crate / "src" / "foo" / "sub.rs").write_text(
            "pub fn ok() {}\n", encoding="utf-8"
        )
        (crate / "src" / "bar" / "mod.rs").write_text("mod leaf;\n", encoding="utf-8")
        (crate / "src" / "bar" / "leaf.rs").write_text(
            "pub fn leaf() {}\n", encoding="utf-8"
        )
        (crate / "src" / "inline_ns" / "nested.rs").write_text(
            "pub fn n() {}\n", encoding="utf-8"
        )
        (crate / "src" / "bin" / "single_tool.rs").write_text(
            "fn main() {}\n", encoding="utf-8"
        )
        (crate / "src" / "bin" / "multi" / "main.rs").write_text(
            "mod cli;\nfn main() {}\n", encoding="utf-8"
        )
        (crate / "src" / "bin" / "multi" / "cli.rs").write_text(
            "pub fn run() {}\n", encoding="utf-8"
        )
        (crate / "tests" / "top_level.rs").write_text(
            "#[test]\nfn t() {}\n", encoding="utf-8"
        )
        (crate / "tests" / "suite" / "main.rs").write_text(
            "mod wired_case;\n", encoding="utf-8"
        )
        (crate / "tests" / "suite" / "wired_case.rs").write_text(
            "#[test]\nfn c() {}\n", encoding="utf-8"
        )
        (crate / "tests" / "assets" / "fixture_sample.rs").write_text(
            "// fixture\n", encoding="utf-8"
        )
        (crate / "target" / "debug" / "generated_ignored.rs").write_text(
            "// build\n", encoding="utf-8"
        )

        clean_orphans = find_orphan_rs_files(scratch / "crates")
        if clean_orphans:
            print(f"❌ Orphan self-test flagged valid files: {clean_orphans}")
            return 1

        # Inject 4 distinct orphan classes (including commented-out `// mod` and unwired subdir)
        orphan_src = (crate / "src" / "orphan_unit.rs").resolve()
        orphan_commented = (crate / "src" / "commented_out.rs").resolve()
        orphan_subdir_mod = (crate / "src" / "dead_dir" / "mod.rs").resolve()
        orphan_subdir_child = (crate / "src" / "dead_dir" / "child.rs").resolve()
        orphan_test = (crate / "tests" / "suite" / "unwired_test.rs").resolve()

        (crate / "src" / "dead_dir").mkdir(parents=True)
        orphan_src.write_text("pub fn dead() {}\n", encoding="utf-8")
        orphan_commented.write_text("pub fn commented() {}\n", encoding="utf-8")
        (crate / "src" / "lib.rs").write_text(
            "pub mod foo;\nmod bar;\n// mod commented_out;\n/* mod orphan_unit; */\npub mod inline_ns { mod nested; }\n",
            encoding="utf-8",
        )
        orphan_subdir_mod.write_text("mod child;\n", encoding="utf-8")
        orphan_subdir_child.write_text("pub fn also_dead() {}\n", encoding="utf-8")
        orphan_test.write_text("#[test]\nfn never_compiled() {}\n", encoding="utf-8")

        detected = set(find_orphan_rs_files(scratch / "crates"))
        expected = {
            orphan_src,
            orphan_commented,
            orphan_subdir_mod,
            orphan_subdir_child,
            orphan_test,
        }
        if detected != expected:
            print(
                f"❌ Orphan self-test mismatch:\n  expected={expected}\n  detected={detected}"
            )
            return 1
        return 0
    finally:
        shutil.rmtree(scratch, ignore_errors=True)


def run_orphan_dart_self_test(repo_root: Path | None = None) -> int:
    """Gate R self-test verifying reachable Dart libraries pass and unimported `.dart` files fail."""
    root = (repo_root or Path(__file__).resolve().parent.parent).resolve()
    scratch = root / "target" / "lint_orphan_dart_selftest"
    shutil.rmtree(scratch, ignore_errors=True)
    try:
        pkg = scratch / "tona"
        lib = pkg / "lib"
        (lib / "src" / "studio").mkdir(parents=True)
        (lib / "src" / "bridge").mkdir(parents=True)
        (pkg / "pubspec.yaml").write_text("name: tona\n", encoding="utf-8")
        (lib / "main.dart").write_text(
            "import 'dart:async';\n"
            "import 'package:flutter/material.dart';\n"
            "import 'package:tona/src/studio/shell.dart';\n"
            "export 'src/bridge/driver.dart';\n"
            "void main() {}\n",
            encoding="utf-8",
        )
        (lib / "src" / "studio" / "shell.dart").write_text(
            "part 'shell_part.dart';\nclass Shell {}\n",
            encoding="utf-8",
        )
        (lib / "src" / "studio" / "shell_part.dart").write_text(
            "part of 'shell.dart';\n",
            encoding="utf-8",
        )
        (lib / "src" / "bridge" / "driver.dart").write_text(
            "import 'driver_stub.dart'\n"
            "    if (dart.library.js_interop) 'driver_web.dart'\n"
            "    if (dart.library.io) 'driver_io.dart';\n",
            encoding="utf-8",
        )
        for leaf in ("driver_stub.dart", "driver_web.dart", "driver_io.dart"):
            (lib / "src" / "bridge" / leaf).write_text("class D {}\n", encoding="utf-8")

        if find_orphan_dart_files(lib):
            print(
                f"❌ Dart orphan self-test flagged reachable files: {find_orphan_dart_files(lib)}"
            )
            return 1

        # Red cases: unimported widget in lib/src/, commented-out import, and orphan lib + part
        orphan_single = (lib / "src" / "unimported_widget.dart").resolve()
        orphan_curves = (lib / "src" / "studio" / "dead_curves.dart").resolve()
        orphan_curves_part = (
            lib / "src" / "studio" / "dead_curves_part.dart"
        ).resolve()
        orphan_single.write_text("class UnimportedWidget {}\n", encoding="utf-8")
        orphan_curves.write_text("part 'dead_curves_part.dart';\n", encoding="utf-8")
        orphan_curves_part.write_text("part of 'dead_curves.dart';\n", encoding="utf-8")
        (lib / "main.dart").write_text(
            (lib / "main.dart").read_text(encoding="utf-8")
            + "// import 'src/unimported_widget.dart';\n"
            + "const String fake = \"import 'src/studio/dead_curves.dart';\";\n",
            encoding="utf-8",
        )

        if not run_orphan_dart_check(scratch):
            print(
                "❌ Dart orphan self-test expected run_orphan_dart_check() to fail (return True)"
            )
            return 1
        detected = set(find_orphan_dart_files(lib))
        expected = {orphan_single, orphan_curves, orphan_curves_part}
        if detected != expected:
            print(
                f"❌ Dart orphan self-test mismatch:\n  expected={expected}\n  detected={detected}"
            )
            return 1
        return 0
    finally:
        shutil.rmtree(scratch, ignore_errors=True)


def main() -> int:
    if "--self-test" in sys.argv[1:]:
        if run_orphan_rs_self_test() != 0:
            return 1
        if run_orphan_dart_self_test() != 0:
            return 1
        print(
            "✅ lint_hygiene_orphans.py Gate R self-test passed (Rust + Dart orphan checks)"
        )
        return 0
    failed = run_orphan_rs_check()
    failed = run_orphan_dart_check() or failed
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
