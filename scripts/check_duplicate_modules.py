#!/usr/bin/env python3
"""Module registry deduplication, module-doc parity, and conflict-marker release gate.

Verifies six repository invariants from the authoritative Rust module registry and
documentation layout:
  1. Canonical `MODULE_*` constants in `crates/tonband/src/modules/mod.rs` have
     unique normalized identifiers (`eq_ident_normalized`).
  2. Registered `ModuleDescriptor` entries across `registry/mod.rs` and `registry/*.rs`
     have unique canonical and normalized names and resolve all `MODULE_*` symbols.
  3. Module `aliases` contain no exact duplicates within a module, no cross-module
     normalized alias collisions, and no alias that shadows another module's
     canonical name.
  4. Per-module `parameter_aliases` and `macro_parameters` contain no conflicting or
     duplicate alias mappings and no duplicate macro slots.
  5. Every `include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/docs/modules/..."))`
     target exists on disk, and `docs/modules/*.md` matches
     `crates/tonband/docs/modules/*.md` 1:1 byte-for-byte.
  6. Repository text files contain zero unresolved Git merge conflict markers.

Run directly:
    python3 -B scripts/check_duplicate_modules.py [--verbose]

Exit code 0 = clean, 1 = violations found.
"""

from __future__ import annotations

import argparse
import os
import re
import sys
from dataclasses import dataclass
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent

MODULES_MOD_REL = Path("crates/tonband/src/modules/mod.rs")
REGISTRY_MAIN_REL = Path("crates/tonband/src/modules/registry/mod.rs")
REGISTRY_SUBDIR_REL = Path("crates/tonband/src/modules/registry")
WORKSPACE_MODULE_DOCS_REL = Path("docs/modules")
CRATE_MODULE_DOCS_REL = Path("crates/tonband/docs/modules")

NORMALIZE_SEPARATORS_RE = re.compile(r"[_\-\s]+")
PUB_MOD_NAMES_RE = re.compile(r"\bpub\s+mod\s+names\s*\{")
CONST_STR_RE = re.compile(
    r'pub\s+const\s+(MODULE_[A-Z0-9_]+|PARAM_[A-Z0-9_]+)\s*:\s*&str\s*=\s*"([^"]+)"\s*;'
)
DESCRIPTOR_START_RE = re.compile(r"\bModuleDescriptor\s*\{")
NAME_FIELD_RE = re.compile(r'\bname\s*:\s*(?:"([^"]+)"|([A-Za-z0-9_:]+))')
CATEGORY_FIELD_RE = re.compile(r'\bcategory\s*:\s*"([^"]+)"')
ALIASES_FIELD_RE = re.compile(r"\baliases\s*:\s*&\[")
PARAM_ALIASES_FIELD_RE = re.compile(r"\bparameter_aliases\s*:\s*&\[")
MACRO_PARAMS_FIELD_RE = re.compile(r"\bmacro_parameters\s*:\s*&\[")
INCLUDE_DOC_RE = re.compile(
    r'include_str!\s*\(\s*concat!\s*\(\s*env!\s*\(\s*"CARGO_MANIFEST_DIR"\s*\)\s*,\s*"([^"]+)"\s*\)\s*\)'
)
QUOTED_STR_RE = re.compile(r'"([^"]*)"')
TUPLE_PAIR_RE = re.compile(
    r'\(\s*(?:"([^"]+)"|(PARAM_[A-Z0-9_]+))\s*,\s*(?:"([^"]+)"|(PARAM_[A-Z0-9_]+))\s*\)'
)

CONFLICT_START_RE = re.compile(r"^<{7}(?: .*)?$")
CONFLICT_MID_RE = re.compile(r"^={7}$")
CONFLICT_END_RE = re.compile(r"^>{7}(?: .*)?$")

CONFLICT_SKIP_DIRS: frozenset[str] = frozenset(
    {
        ".git",
        ".dart_tool",
        ".agents",
        "node_modules",
        "target",
        "build",
        "dist",
        "out",
        "third_party",
        "__pycache__",
        ".pytest_cache",
    }
)
CONFLICT_SCAN_EXTS: frozenset[str] = frozenset(
    {
        ".rs",
        ".toml",
        ".lock",
        ".ts",
        ".tsx",
        ".mts",
        ".js",
        ".mjs",
        ".cjs",
        ".json",
        ".dart",
        ".yaml",
        ".yml",
        ".py",
        ".sh",
        ".md",
        ".tona",
        ".wgsl",
        ".html",
        ".css",
        ".c",
        ".h",
        ".swift",
        ".kt",
    }
)
CONFLICT_SCAN_FILENAMES: frozenset[str] = frozenset(
    {"Justfile", "LICENSE-MIT", "LICENSE-APACHE", ".gitignore"}
)
MAX_CONFLICT_SCAN_BYTES = 8 * 1024 * 1024


@dataclass(frozen=True)
class ParsedDescriptor:
    """Authoritative metadata parsed from a single `ModuleDescriptor { ... }` block."""

    source_file: Path
    line: int
    raw_name_token: str
    canonical_name: str
    category: str
    aliases: tuple[str, ...]
    parameter_aliases: tuple[tuple[str, str], ...]
    macro_parameters: tuple[str, ...]
    included_doc_rel: str | None


@dataclass(frozen=True)
class AuditReport:
    """Structured result of running all duplicate-module and release-parity gates."""

    errors: tuple[str, ...]
    warnings: tuple[str, ...]
    module_count: int
    doc_count: int
    scanned_text_files: int

    @property
    def ok(self) -> bool:
        return not self.errors


def normalize_ident(value: str) -> str:
    """Mirror `tonband::modules::registry::eq_ident_normalized`."""
    return NORMALIZE_SEPARATORS_RE.sub("", value.strip()).lower()


def _find_balanced_span(
    text: str, open_index: int, open_ch: str, close_ch: str
) -> str | None:
    """Return substring inside matching `open_ch`..`close_ch`, skipping strings/comments."""
    depth = 0
    in_str = False
    in_line_comment = False
    i = open_index
    n = len(text)
    while i < n:
        ch = text[i]
        if in_line_comment:
            if ch == "\n":
                in_line_comment = False
            i += 1
            continue
        if in_str:
            if ch == "\\" and i + 1 < n:
                i += 2
                continue
            if ch == '"':
                in_str = False
            i += 1
            continue
        if ch == "/" and i + 1 < n and text[i + 1] == "/":
            in_line_comment = True
            i += 2
            continue
        if ch == '"':
            in_str = True
            i += 1
            continue
        if ch == open_ch:
            depth += 1
        elif ch == close_ch:
            depth -= 1
            if depth == 0:
                return text[open_index + 1 : i]
        i += 1
    return None


def _strip_line_comments(text: str) -> str:
    """Remove `//` comments outside string literals so commented items are ignored."""
    cleaned_lines: list[str] = []
    for raw_line in text.splitlines():
        in_str = False
        out_chars: list[str] = []
        i = 0
        while i < len(raw_line):
            ch = raw_line[i]
            if in_str:
                out_chars.append(ch)
                if ch == "\\" and i + 1 < len(raw_line):
                    out_chars.append(raw_line[i + 1])
                    i += 2
                    continue
                if ch == '"':
                    in_str = False
                i += 1
                continue
            if ch == "/" and i + 1 < len(raw_line) and raw_line[i + 1] == "/":
                break
            if ch == '"':
                in_str = True
            out_chars.append(ch)
            i += 1
        cleaned_lines.append("".join(out_chars))
    return "\n".join(cleaned_lines)


def parse_name_constants(
    modules_mod_path: Path,
) -> tuple[dict[str, str], dict[str, str], list[str]]:
    """Parse `MODULE_*` and `PARAM_*` string constants from `modules/mod.rs`."""
    errors: list[str] = []
    module_consts: dict[str, str] = {}
    param_consts: dict[str, str] = {}
    if not modules_mod_path.is_file():
        return module_consts, param_consts, [f"Missing file: {modules_mod_path}"]

    text = modules_mod_path.read_text(encoding="utf-8")
    mod_match = PUB_MOD_NAMES_RE.search(text)
    if mod_match is None:
        return (
            module_consts,
            param_consts,
            [f"Missing `pub mod names` in {modules_mod_path}"],
        )

    brace_idx = text.index("{", mod_match.start())
    body = _find_balanced_span(text, brace_idx, "{", "}")
    if body is None:
        return (
            module_consts,
            param_consts,
            [f"Unclosed `pub mod names` block in {modules_mod_path}"],
        )

    seen_norm: dict[str, tuple[str, str]] = {}
    for match in CONST_STR_RE.finditer(_strip_line_comments(body)):
        ident, literal = match.group(1), match.group(2)
        if ident.startswith("MODULE_"):
            module_consts[ident] = literal
            norm = normalize_ident(literal)
            if norm in seen_norm:
                prev_ident, prev_lit = seen_norm[norm]
                errors.append(
                    f"Duplicate canonical MODULE_* value: {ident}={literal!r} collides "
                    f"with {prev_ident}={prev_lit!r} (normalized {norm!r})"
                )
            else:
                seen_norm[norm] = (ident, literal)
        else:
            param_consts[ident] = literal

    return module_consts, param_consts, errors


def _extract_bracket_list(block: str, header_re: re.Pattern[str]) -> str:
    match = header_re.search(block)
    if match is None:
        return ""
    bracket_idx = block.index("[", match.start())
    span = _find_balanced_span(block, bracket_idx, "[", "]")
    return "" if span is None else _strip_line_comments(span)


def parse_registry_descriptors(
    root: Path,
    module_consts: dict[str, str],
    param_consts: dict[str, str],
) -> tuple[list[ParsedDescriptor], list[str]]:
    """Parse all `ModuleDescriptor { ... }` registrations across `registry*.rs`."""
    errors: list[str] = []
    descriptors: list[ParsedDescriptor] = []
    registry_files: list[Path] = []

    main_path = root / REGISTRY_MAIN_REL
    if main_path.is_file():
        registry_files.append(main_path)
    else:
        errors.append(f"Missing registry file: {REGISTRY_MAIN_REL}")
        return descriptors, errors

    subdir = root / REGISTRY_SUBDIR_REL
    if subdir.is_dir():
        registry_files.extend(p for p in sorted(subdir.glob("*.rs")) if p != main_path)

    for file_path in registry_files:
        rel_path = file_path.relative_to(root)
        text = file_path.read_text(encoding="utf-8")
        # Exclude `#[cfg(test)] mod tests` blocks from production descriptor checks.
        test_mod = re.search(r"#\[\s*cfg\s*\(\s*test\s*\)\s*\]", text)
        scan_text = text[: test_mod.start()] if test_mod else text

        for match in DESCRIPTOR_START_RE.finditer(scan_text):
            line_start = scan_text.rfind("\n", 0, match.start()) + 1
            if scan_text[line_start : match.start()].lstrip().startswith("//"):
                continue
            brace_idx = scan_text.index("{", match.start())
            block = _find_balanced_span(scan_text, brace_idx, "{", "}")
            if block is None:
                continue
            clean_block = _strip_line_comments(block)
            name_match = NAME_FIELD_RE.search(clean_block)
            cat_match = CATEGORY_FIELD_RE.search(clean_block)
            if name_match is None or cat_match is None:
                # Struct definition (`pub name: &'static str`) rather than literal.
                continue

            lineno = scan_text.count("\n", 0, match.start()) + 1
            lit_name, sym_name = name_match.group(1), name_match.group(2)
            if lit_name is not None:
                raw_token = f'"{lit_name}"'
                canonical = lit_name
            else:
                short_sym = sym_name.rsplit("::", 1)[-1]
                raw_token = short_sym
                resolved = module_consts.get(short_sym)
                if resolved is None:
                    errors.append(
                        f"{rel_path}:{lineno}: unresolved module constant `{sym_name}`"
                    )
                    continue
                canonical = resolved

            aliases = tuple(
                QUOTED_STR_RE.findall(
                    _extract_bracket_list(clean_block, ALIASES_FIELD_RE)
                )
            )
            macro_params = tuple(
                QUOTED_STR_RE.findall(
                    _extract_bracket_list(clean_block, MACRO_PARAMS_FIELD_RE)
                )
            )
            param_pairs: list[tuple[str, str]] = []
            for pair in TUPLE_PAIR_RE.finditer(
                _extract_bracket_list(clean_block, PARAM_ALIASES_FIELD_RE)
            ):
                src = pair.group(1) or param_consts.get(pair.group(2), "")
                dst = pair.group(3) or param_consts.get(pair.group(4), "")
                if not src or not dst:
                    errors.append(
                        f"{rel_path}:{lineno} ({canonical}): unresolved PARAM_* constant in parameter_aliases"
                    )
                    continue
                param_pairs.append((src, dst))

            inc_match = INCLUDE_DOC_RE.search(clean_block)
            included_doc = inc_match.group(1).lstrip("/") if inc_match else None

            descriptors.append(
                ParsedDescriptor(
                    source_file=rel_path,
                    line=lineno,
                    raw_name_token=raw_token,
                    canonical_name=canonical,
                    category=cat_match.group(1),
                    aliases=aliases,
                    parameter_aliases=tuple(param_pairs),
                    macro_parameters=macro_params,
                    included_doc_rel=included_doc,
                )
            )

    return descriptors, errors


def check_descriptor_uniqueness(
    root: Path, descriptors: list[ParsedDescriptor]
) -> tuple[list[str], list[str]]:
    """Validate canonical names, aliases, parameter aliases, macro params, and doc paths."""
    errors: list[str] = []
    warnings: list[str] = []

    canonical_by_norm: dict[str, ParsedDescriptor] = {}
    for desc in descriptors:
        norm = normalize_ident(desc.canonical_name)
        if not norm:
            errors.append(
                f"{desc.source_file}:{desc.line}: empty canonical module name"
            )
            continue
        prev = canonical_by_norm.get(norm)
        if prev is not None:
            errors.append(
                f"{desc.source_file}:{desc.line}: duplicate module registration "
                f"`{desc.canonical_name}` (already registered as `{prev.canonical_name}` "
                f"at {prev.source_file}:{prev.line})"
            )
        else:
            canonical_by_norm[norm] = desc

    alias_owner_by_norm: dict[str, tuple[ParsedDescriptor, str]] = {}
    crate_root = root / "crates" / "tonband"

    for desc in descriptors:
        self_norm = normalize_ident(desc.canonical_name)
        seen_self_aliases: set[str] = set()
        for alias in desc.aliases:
            alias_norm = normalize_ident(alias)
            if not alias_norm:
                errors.append(
                    f"{desc.source_file}:{desc.line} ({desc.canonical_name}): empty alias string"
                )
                continue
            if alias_norm in seen_self_aliases:
                errors.append(
                    f"{desc.source_file}:{desc.line} ({desc.canonical_name}): duplicate alias "
                    f"`{alias}` on same module"
                )
                continue
            seen_self_aliases.add(alias_norm)

            if alias_norm == self_norm:
                errors.append(
                    f"{desc.source_file}:{desc.line} ({desc.canonical_name}): redundant "
                    f"spelling-only alias `{alias}` (resolved automatically by eq_ident_normalized)"
                )
                continue

            shadowed = canonical_by_norm.get(alias_norm)
            if shadowed is not None and shadowed.canonical_name != desc.canonical_name:
                errors.append(
                    f"{desc.source_file}:{desc.line} ({desc.canonical_name}): alias `{alias}` "
                    f"shadows canonical module `{shadowed.canonical_name}` "
                    f"({shadowed.source_file}:{shadowed.line})"
                )
                continue

            prev_owner = alias_owner_by_norm.get(alias_norm)
            if (
                prev_owner is not None
                and prev_owner[0].canonical_name != desc.canonical_name
            ):
                other_desc, other_alias = prev_owner
                errors.append(
                    f"{desc.source_file}:{desc.line} ({desc.canonical_name}): alias `{alias}` "
                    f"collides with alias `{other_alias}` on `{other_desc.canonical_name}` "
                    f"({other_desc.source_file}:{other_desc.line})"
                )
            else:
                alias_owner_by_norm[alias_norm] = (desc, alias)

        seen_param_aliases: dict[str, str] = {}
        for alias_key, target_param in desc.parameter_aliases:
            key_lower = alias_key.strip().lower()
            prev_target = seen_param_aliases.get(key_lower)
            if prev_target is not None:
                if prev_target == target_param:
                    errors.append(
                        f"{desc.source_file}:{desc.line} ({desc.canonical_name}): duplicate "
                        f"parameter_aliases entry `({alias_key!r}, {target_param!r})`"
                    )
                else:
                    errors.append(
                        f"{desc.source_file}:{desc.line} ({desc.canonical_name}): conflicting "
                        f"parameter alias `{alias_key}` -> `{target_param}` (already mapped to `{prev_target}`)"
                    )
            else:
                seen_param_aliases[key_lower] = target_param

        seen_macros: set[str] = set()
        for macro_param in desc.macro_parameters:
            norm_macro = normalize_ident(macro_param)
            if norm_macro in seen_macros:
                errors.append(
                    f"{desc.source_file}:{desc.line} ({desc.canonical_name}): duplicate "
                    f"macro_parameters entry `{macro_param}`"
                )
            else:
                seen_macros.add(norm_macro)

        if desc.included_doc_rel is not None:
            doc_file = crate_root / desc.included_doc_rel
            if not doc_file.is_file():
                errors.append(
                    f"{desc.source_file}:{desc.line} ({desc.canonical_name}): missing "
                    f"included doc `{doc_file.relative_to(root)}`"
                )

    return errors, warnings


def check_module_docs_parity(root: Path) -> tuple[list[str], int]:
    """Ensure `docs/modules/*.md` and `crates/tonband/docs/modules/*.md` match byte-for-byte."""
    errors: list[str] = []
    ws_dir = root / WORKSPACE_MODULE_DOCS_REL
    crate_dir = root / CRATE_MODULE_DOCS_REL
    if not ws_dir.is_dir():
        return [f"Missing directory: {WORKSPACE_MODULE_DOCS_REL}"], 0
    if not crate_dir.is_dir():
        return [f"Missing directory: {CRATE_MODULE_DOCS_REL}"], 0

    ws_files = {p.name: p for p in ws_dir.glob("*.md") if p.is_file()}
    crate_files = {p.name: p for p in crate_dir.glob("*.md") if p.is_file()}

    for only_ws in sorted(ws_files.keys() - crate_files.keys()):
        errors.append(
            f"Module doc `{only_ws}` exists in `{WORKSPACE_MODULE_DOCS_REL}` "
            f"but is missing from `{CRATE_MODULE_DOCS_REL}`"
        )
    for only_crate in sorted(crate_files.keys() - ws_files.keys()):
        errors.append(
            f"Module doc `{only_crate}` exists in `{CRATE_MODULE_DOCS_REL}` "
            f"but is missing from `{WORKSPACE_MODULE_DOCS_REL}`"
        )
    for shared in sorted(ws_files.keys() & crate_files.keys()):
        if ws_files[shared].read_bytes() != crate_files[shared].read_bytes():
            errors.append(
                f"Module doc drift: `{WORKSPACE_MODULE_DOCS_REL / shared}` differs from "
                f"`{CRATE_MODULE_DOCS_REL / shared}`"
            )

    return errors, len(ws_files)


def scan_conflict_marker_lines(lines: list[str]) -> list[int]:
    """Return 1-indexed start lines of unresolved Git merge conflict blocks (`<<<<<<<`..`=======`..`>>>>>>>`)."""
    hits: list[int] = []
    open_start: int | None = None
    saw_mid = False
    for lineno, line in enumerate(lines, start=1):
        if CONFLICT_START_RE.match(line):
            if open_start is not None:
                hits.append(open_start)
            open_start = lineno
            saw_mid = False
        elif open_start is not None and CONFLICT_MID_RE.match(line):
            saw_mid = True
        elif CONFLICT_END_RE.match(line):
            if open_start is not None and saw_mid:
                hits.append(open_start)
            else:
                hits.append(lineno)
            open_start = None
            saw_mid = False
    if open_start is not None:
        hits.append(open_start)
    return hits


def check_merge_conflict_markers(root: Path) -> tuple[list[str], int]:
    """Scan repository source, config, lock, and doc files for unresolved merge markers."""
    errors: list[str] = []
    scanned = 0
    resolved_root = root.resolve()

    for dirpath, dirnames, filenames in os.walk(resolved_root):
        dirnames[:] = sorted(d for d in dirnames if d not in CONFLICT_SKIP_DIRS)
        for filename in sorted(filenames):
            full_path = Path(dirpath) / filename
            if (
                full_path.suffix not in CONFLICT_SCAN_EXTS
                and filename not in CONFLICT_SCAN_FILENAMES
            ):
                continue
            try:
                if full_path.stat().st_size > MAX_CONFLICT_SCAN_BYTES:
                    continue
                lines = full_path.read_text(
                    encoding="utf-8", errors="replace"
                ).splitlines()
            except OSError:
                continue
            scanned += 1
            marker_lines = scan_conflict_marker_lines(lines)
            if marker_lines:
                rel = full_path.relative_to(resolved_root)
                for lineno in marker_lines:
                    errors.append(
                        f"{rel}:{lineno}: unresolved Git merge conflict marker"
                    )

    return errors, scanned


def run_audit(root: Path = REPO_ROOT) -> AuditReport:
    """Execute all six duplicate-module, module-doc parity, and conflict-marker checks."""
    resolved = root.resolve()
    errors: list[str] = []
    warnings: list[str] = []

    module_consts, param_consts, const_errs = parse_name_constants(
        resolved / MODULES_MOD_REL
    )
    errors.extend(const_errs)

    descriptors, parse_errs = parse_registry_descriptors(
        resolved, module_consts, param_consts
    )
    errors.extend(parse_errs)

    if descriptors:
        uniq_errs, uniq_warns = check_descriptor_uniqueness(resolved, descriptors)
        errors.extend(uniq_errs)
        warnings.extend(uniq_warns)
    elif not parse_errs:
        errors.append("Zero `ModuleDescriptor` entries parsed from module registry")

    doc_errs, doc_count = check_module_docs_parity(resolved)
    errors.extend(doc_errs)

    conflict_errs, scanned_files = check_merge_conflict_markers(resolved)
    errors.extend(conflict_errs)

    return AuditReport(
        errors=tuple(errors),
        warnings=tuple(warnings),
        module_count=len(descriptors),
        doc_count=doc_count,
        scanned_text_files=scanned_files,
    )


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--verbose",
        action="store_true",
        help="Print informational notes (such as spelling-only aliases).",
    )
    args = parser.parse_args(argv)

    report = run_audit(REPO_ROOT)
    print(
        f"Audited {report.module_count} registered modules, "
        f"{report.doc_count} paired module docs, and "
        f"{report.scanned_text_files} repository text files."
    )

    if args.verbose and report.warnings:
        print(f"\nInformational notes ({len(report.warnings)}):")
        for note in report.warnings:
            print(f"  - {note}")

    if report.errors:
        print(f"\nFAILED ({len(report.errors)} violation(s)):")
        for err in report.errors:
            print(f"  - {err}")
        return 1

    print("✅ All duplicate-module, doc-parity, and conflict-marker checks passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
