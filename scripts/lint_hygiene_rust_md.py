"""Rust silent-drop / untyped-json checks and Markdown machine-path hygiene checks."""

from __future__ import annotations

import os
import re
import sys
from collections.abc import Callable
from pathlib import Path


def _read_lines_or_warn(path: Path) -> list[str] | None:
    """Read `path` as lines or log an explicit warning to stderr on `OSError`."""
    try:
        return path.read_text(errors="replace").splitlines()
    except OSError as err:
        print(f"  ⚠  Skipping unreadable file {path}: {err}", file=sys.stderr)
        return None


REPO_ROOT = Path(__file__).resolve().parent.parent

EMPTY_ERR_ARM_HEAD_RE = re.compile(r"\bErr\(\s*_[A-Za-z0-9_]+\s*\)\s*=>")
AND_LET_OK_RE = re.compile(r"&&\s*let\s+Ok\(")

# Allowed `&& let Ok(...)` right-hand sides where absence is normal control flow rather
# than a swallowed I/O, JSON, lens, or compiler error:
# - Bevy ECS queries & camera projections
# - Lock-free real-time SPSC ringbuffer chunk probes
# - Lexical token/number/Scala parsing
# - Channel/mutex/clipboard/host/JS-reflection probes
EXEMPT_AND_LET_OK_RHS_RE = re.compile(
    r"\.(?:get|get_mut|get_many|get_many_mut|single|single_mut|get_entity"
    r"|world_to_viewport|viewport_to_world_2d"
    r"|write_chunk|write_chunk_uninit|read_chunk|pop"
    r"|parse|recv|try_recv|lock|try_lock|get_text)\b"
    r"|\bLexer::new\b|\btry_from\b|\bfrom_scl\b|\bfrom_kbm\b"
    r"|\bcpal::host_from_id\b|\bjs_sys::Reflect::get\b"
)

PROD_JSON_OBJECT_MACRO_RE = re.compile(r"\bjson!\s*\(\s*\{")
CFG_TEST_ATTR_RE = re.compile(r"^\s*#\[\s*cfg\s*\([^)]*\btest\b")
CFG_NOT_TEST_RE = re.compile(r"\bnot\s*\(\s*test\b")

MD_MACHINE_PATH_RE = re.compile(
    r"/usr/local/[^/\s'\"]+/[h]ome/"
    r"|/[h]ome/(?!runner/|ubuntu/|user/)[a-zA-Z0-9._-]+/"
    r"|/[U]sers/"
    r"|[A-Za-z]:(?:\\{1,2}|/)[Uu]sers(?:\\{1,2}|/)"
    r"|\bfile:///"
    r"|\.c\.[a-z0-9-]+\.(?:com|example)\b"
)

MD_SKIP_DIRS = {
    "node_modules",
    "target",
    "build",
    "pkg",
    ".git",
    "dist",
    "out",
    ".dart_tool",
    ".agents",
    "qemu",
    "third_party",
    "wasm",
}
RUST_SCAN_DIRS = ["crates/", "firmware/", "tools/"] + (
    ["fuzz/"] if os.path.isdir("fuzz") else []
)


def _strip_rust_code_line(line: str) -> str:
    """Strip `//` line comments and double-quoted string literals for brace counting."""
    out: list[str] = []
    i = 0
    in_str = False
    n = len(line)
    while i < n:
        ch = line[i]
        if in_str:
            if ch == "\\" and i + 1 < n:
                i += 2
                continue
            if ch == '"':
                in_str = False
            i += 1
            continue
        if ch == "/" and i + 1 < n and line[i + 1] == "/":
            break
        if ch == '"':
            in_str = True
            i += 1
            continue
        out.append(ch)
        i += 1
    return "".join(out)


def find_cfg_test_line_ranges(lines: list[str]) -> list[tuple[int, int]]:
    """Return 1-indexed `(start_line, end_line)` spans guarded by `#[cfg(test)]`."""
    ranges: list[tuple[int, int]] = []
    pending_start: int | None = None
    brace_depth = 0
    in_item = False

    for lineno, raw in enumerate(lines, start=1):
        stripped = raw.strip()
        if not in_item:
            if (
                pending_start is None
                and CFG_TEST_ATTR_RE.search(raw)
                and not CFG_NOT_TEST_RE.search(raw)
            ):
                pending_start = lineno
            if pending_start is not None:
                if stripped.startswith(("#[", "//")) or not stripped:
                    continue
                code = _strip_rust_code_line(raw)
                opens = code.count("{")
                closes = code.count("}")
                if opens > 0:
                    brace_depth = opens - closes
                    if brace_depth <= 0:
                        ranges.append((pending_start, lineno))
                        pending_start = None
                    else:
                        in_item = True
                elif ";" in code:
                    ranges.append((pending_start, lineno))
                    pending_start = None
        else:
            code = _strip_rust_code_line(raw)
            brace_depth += code.count("{") - code.count("}")
            if brace_depth <= 0:
                ranges.append((pending_start or lineno, lineno))
                pending_start = None
                in_item = False
                brace_depth = 0

    if pending_start is not None:
        ranges.append((pending_start, len(lines)))
    return ranges


def _in_ranges(lineno: int, ranges: list[tuple[int, int]]) -> bool:
    return any(start <= lineno <= end for start, end in ranges)


def scan_empty_err_arm_lines(
    lines: list[str],
    is_nolinted_fn: Callable[[list[str], int], bool] | None = None,
) -> list[tuple[int, str]]:
    """Return `(lineno, stripped_line)` hits for empty `Err(_ident) => {}` match arms."""
    empty_rhs_re = re.compile(r"^(?:\{\s*\}|\(\s*\))")
    hits: list[tuple[int, str]] = []
    for idx, line in enumerate(lines):
        lineno = idx + 1
        code = _strip_rust_code_line(line)
        m = EMPTY_ERR_ARM_HEAD_RE.search(code)
        if not m:
            continue
        if is_nolinted_fn is not None and is_nolinted_fn(lines, lineno):
            continue
        after = code[m.end() :].strip()
        if empty_rhs_re.match(after):
            hits.append((lineno, line.strip()))
            continue
        if not after and idx + 1 < len(lines):
            next_code = _strip_rust_code_line(lines[idx + 1]).strip()
            if empty_rhs_re.match(next_code):
                hits.append((lineno, line.strip()))
                continue
        if after == "{":
            body_has_code = False
            found_close = False
            for j in range(idx + 1, min(idx + 12, len(lines))):
                inner = _strip_rust_code_line(lines[j]).strip()
                if inner in {"}", "},"}:
                    found_close = True
                    break
                if inner:
                    body_has_code = True
                    break
            if found_close and not body_has_code:
                hits.append((lineno, line.strip()))
    return hits


def scan_and_let_ok_lines(
    lines: list[str],
    is_nolinted_fn: Callable[[list[str], int], bool] | None = None,
) -> list[tuple[int, str]]:
    """Return `(lineno, stripped_line)` hits for non-exempt `&& let Ok(...)` chains."""
    hits: list[tuple[int, str]] = []
    for idx, line in enumerate(lines):
        lineno = idx + 1
        stripped = line.lstrip()
        if stripped.startswith("//") or not AND_LET_OK_RE.search(line):
            continue
        if is_nolinted_fn is not None and is_nolinted_fn(lines, lineno):
            continue
        window = " ".join(s.strip() for s in lines[idx : min(idx + 4, len(lines))])
        if EXEMPT_AND_LET_OK_RHS_RE.search(window):
            continue
        hits.append((lineno, line.strip()))
    return hits


def _is_rust_prod_src_file(path: Path, base_root: Path = REPO_ROOT) -> bool:
    rel = path.relative_to(base_root) if path.is_relative_to(base_root) else path
    parts = rel.parts
    if not parts or "src" not in parts:
        return False
    if parts[0] in ("crates", "tools"):
        if len(parts) < 3:
            return False
    elif parts[0] in ("firmware", "fuzz"):
        if len(parts) < 2:
            return False
    else:
        return False
    if "tests" in parts or any(p.endswith("_tests") for p in parts):
        return False
    return not (rel.name == "tests.rs" or rel.name.endswith("_test.rs"))


BANNED_NON_SUPPRESSIBLE_LINT_RE = re.compile(
    r"\b(?:allow|expect)\s*\([\s\S]*?\b(?:clippy::)?(?:missing_docs|unsafe_code|too_many_lines|too_many_arguments|type_complexity|cognitive_complexity)\b"
)
ATTR_ALLOW_RE = re.compile(r"(?<![A-Za-z0-9_])allow\s*\(")
ATTR_EXPECT_RE = re.compile(r"(?<![A-Za-z0-9_])expect\s*\(")
MULTILINE_TEST_SKIP_RE = re.compile(
    r"\blet\s+Ok\s*\([^;={}]+?\)\s*=\s*[^;]+?\belse\s*\{\s*return\s*;\s*\}"
)
RUST_TEST_FILE_RE = re.compile(
    r"^(?!.*/src/bin/).*(?:(?:^|/)(?:tests|[^/]*_tests)/|(?:^|/|_)(?:tests|test)\.rs$)"
)


def scan_rust_attr_and_skip_guard_lines(
    lines: list[str],
    *,
    is_test_file: bool = False,
) -> list[tuple[int, str, str]]:
    """Return `(lineno, category, snippet)` for multi-line/nested Rust attribute & test skip-guard violations."""
    hits: list[tuple[int, str, str]] = []
    stripped_lines = [_strip_rust_code_line(line) for line in lines]

    line_offsets: list[int] = []
    pos = 0
    for s in stripped_lines:
        line_offsets.append(pos)
        pos += len(s) + 1
    joined = "\n".join(stripped_lines)

    def offset_to_lineno(off: int) -> int:
        lo, hi = 0, len(line_offsets) - 1
        while lo <= hi:
            mid = (lo + hi) // 2
            if line_offsets[mid] <= off:
                lo = mid + 1
            else:
                hi = mid - 1
        return max(1, lo)

    idx = 0
    n = len(joined)
    while idx < n:
        if joined[idx] == "#":
            is_inner = idx + 2 < n and joined[idx + 1] == "!" and joined[idx + 2] == "["
            is_outer = idx + 1 < n and joined[idx + 1] == "["
            if is_inner or is_outer:
                start = idx
                open_idx = idx + (2 if is_inner else 1)
                depth = 1
                cur = open_idx + 1
                while cur < n and depth > 0:
                    if joined[cur] == "[":
                        depth += 1
                    elif joined[cur] == "]":
                        depth -= 1
                    cur += 1
                attr_body = (
                    joined[open_idx + 1 : cur - 1]
                    if depth == 0
                    else joined[open_idx + 1 :]
                )
                lineno = offset_to_lineno(start)
                line_preview = lines[lineno - 1].strip()
                if BANNED_NON_SUPPRESSIBLE_LINT_RE.search(attr_body):
                    hits.append((lineno, "non-suppressible", line_preview))
                elif is_inner and (
                    ATTR_ALLOW_RE.search(attr_body) or ATTR_EXPECT_RE.search(attr_body)
                ):
                    hits.append((lineno, "module-level", line_preview))
                elif ATTR_ALLOW_RE.search(attr_body):
                    hits.append((lineno, "#[allow", line_preview))
                idx = cur
                continue
        idx += 1

    cfg_ranges = find_cfg_test_line_ranges(lines)
    for match in MULTILINE_TEST_SKIP_RE.finditer(joined):
        lineno = offset_to_lineno(match.start())
        if is_test_file or _in_ranges(lineno, cfg_ranges):
            hits.append((lineno, "else { return; }", lines[lineno - 1].strip()))
    return hits


def run_rust_attr_and_skip_guard_check(
    source_files_fn: Callable[[list[str], set[str]], list[Path]],
    is_nolinted_fn: Callable[[list[str], int], bool] | None = None,
) -> bool:
    """Flag nested/multi-line Rust attribute suppressions and multi-line test `else { return; }` guards."""
    name = "Rust: nested/multi-line #[allow] / #![cfg_attr] & test skip-guards"
    print(f"=== {name} ===")
    hits: list[str] = []
    for path in source_files_fn(RUST_SCAN_DIRS, {".rs"}):
        lines = _read_lines_or_warn(path)
        if lines is None:
            continue
        is_test_file = bool(RUST_TEST_FILE_RE.search(path.as_posix()))
        for lineno, category, text in scan_rust_attr_and_skip_guard_lines(
            lines, is_test_file=is_test_file
        ):
            if (
                category == "else { return; }"
                and is_nolinted_fn is not None
                and is_nolinted_fn(lines, lineno)
            ):
                continue
            hits.append(f"  {path}:{lineno}: [{category}] {text}")
    if hits:
        for hit in hits:
            print(hit)
        print(
            "^^^ Remove nested/multi-line #[allow], #![cfg_attr(..., allow/expect)], banned complexity suppressions, or test `else { return; }` skip-guards."
        )
        print(f"FAILED CHECK: {name}")
        return True
    print("  ✓ clean")
    return False


def scan_prod_json_object_lines(
    lines: list[str],
    is_nolinted_fn: Callable[[list[str], int], bool] | None = None,
) -> list[tuple[int, str]]:
    """Return `(lineno, stripped_line)` hits for `json!({ ... })` outside `#[cfg(test)]`."""
    cfg_ranges = find_cfg_test_line_ranges(lines)
    hits: list[tuple[int, str]] = []
    for lineno, line in enumerate(lines, start=1):
        if line.lstrip().startswith("//") or not PROD_JSON_OBJECT_MACRO_RE.search(line):
            continue
        if _in_ranges(lineno, cfg_ranges):
            continue
        if is_nolinted_fn is not None and is_nolinted_fn(lines, lineno):
            continue
        hits.append((lineno, line.strip()))
    return hits


def run_rust_empty_err_arm_check(
    source_files_fn: Callable[[list[str], set[str]], list[Path]],
    is_nolinted_fn: Callable[[list[str], int], bool],
) -> bool:
    """Flag empty `Err(_ident) => {}` match arms across Rust crates."""
    name = "Rust: Err(_ident) => {} (empty error match arm)"
    print(f"=== {name} ===")
    hits: list[str] = []
    for path in source_files_fn(RUST_SCAN_DIRS, {".rs"}):
        lines = _read_lines_or_warn(path)
        if lines is None:
            continue
        for lineno, text in scan_empty_err_arm_lines(lines, is_nolinted_fn):
            hits.append(f"  {path}:{lineno}: {text}")
    if hits:
        for hit in hits:
            print(hit)
        print(
            "^^^ Empty `Err(_ident) => {}` swallows errors silently. Log, propagate, or "
            "handle the error explicitly."
        )
        print(f"FAILED CHECK: {name}")
        return True
    print("  ✓ clean")
    return False


def run_rust_and_let_ok_check(
    source_files_fn: Callable[[list[str], set[str]], list[Path]],
    is_nolinted_fn: Callable[[list[str], int], bool],
) -> bool:
    """Flag silent `&& let Ok(...)` drops on fallible I/O, JSON, lens, and compile calls."""
    name = "Rust: && let Ok(...) (silent fallible Result drop)"
    print(f"=== {name} ===")
    hits: list[str] = []
    for path in source_files_fn(RUST_SCAN_DIRS, {".rs"}):
        lines = _read_lines_or_warn(path)
        if lines is None:
            continue
        for lineno, text in scan_and_let_ok_lines(lines, is_nolinted_fn):
            hits.append(f"  {path}:{lineno}: {text}")
    if hits:
        for hit in hits:
            print(hit)
        print(
            "^^^ Silent `&& let Ok(...)` discards errors from fallible I/O, JSON, lens, or "
            "compiler calls. Match explicitly and log/propagate Err(err)."
        )
        print(f"FAILED CHECK: {name}")
        return True
    print("  ✓ clean")
    return False


def run_rust_prod_json_macro_check(
    source_files_fn: Callable[[list[str], set[str]], list[Path]],
    is_nolinted_fn: Callable[[list[str], int], bool],
    base_root: Path = REPO_ROOT,
) -> bool:
    """Flag production `serde_json::json!({ ... })` in `crates/*/src/` outside tests."""
    name = "Rust: production serde_json::json!({ ... }) untyped object literal"
    print(f"=== {name} ===")
    hits: list[str] = []
    for path in source_files_fn(RUST_SCAN_DIRS, {".rs"}):
        if not _is_rust_prod_src_file(path, base_root):
            continue
        lines = _read_lines_or_warn(path)
        if lines is None:
            continue
        for lineno, text in scan_prod_json_object_lines(lines, is_nolinted_fn):
            hits.append(f"  {path}:{lineno}: {text}")
    if hits:
        for hit in hits:
            print(hit)
        print(
            "^^^ Replace ad-hoc production `serde_json::json!({ ... })` objects in "
            "`crates/*/src/` with `#[derive(Serialize)]` structs/enums."
        )
        print(f"FAILED CHECK: {name}")
        return True
    print("  ✓ clean")
    return False


def scan_markdown_machine_paths(
    md_path: Path, lines: list[str]
) -> list[tuple[int, str]]:
    """Return `(lineno, stripped_line)` hits for machine-specific paths in `.md` files."""
    if md_path.name in {"AGENTS.md", "AGENT.md"}:
        return []
    hits: list[tuple[int, str]] = []
    for lineno, line in enumerate(lines, start=1):
        if MD_MACHINE_PATH_RE.search(line):
            hits.append((lineno, line.strip()))
    return hits


def _iter_repo_markdown_files(root: Path) -> list[Path]:
    resolved_root = root.resolve()
    files: list[Path] = []
    for dirpath, dirnames, filenames in os.walk(resolved_root):
        dirnames[:] = [
            d for d in dirnames if d not in MD_SKIP_DIRS and not d.startswith(".")
        ]
        for filename in filenames:
            if not filename.endswith(".md") or filename.startswith("."):
                continue
            files.append(Path(dirpath) / filename)
    return sorted(files)


def run_markdown_machine_path_check(root: Path = REPO_ROOT) -> bool:
    """Flag machine-specific home paths or workstation hostnames in `.md` docs."""
    name = "Markdown: machine-specific path or hostname literal"
    print(f"=== {name} ===")
    resolved_root = root.resolve()
    hits: list[str] = []
    for md_path in _iter_repo_markdown_files(resolved_root):
        lines = _read_lines_or_warn(md_path)
        if lines is None:
            continue
        rel_path = (
            md_path.relative_to(resolved_root)
            if md_path.is_relative_to(resolved_root)
            else md_path
        )
        for lineno, text in scan_markdown_machine_paths(rel_path, lines):
            hits.append(f"  {rel_path}:{lineno}: {text}")
    if hits:
        for hit in hits:
            print(hit)
        print(
            "^^^ Never commit machine-specific paths or personal workstation hostnames in Markdown files."
        )
        print(f"FAILED CHECK: {name}")
        return True
    print("  ✓ clean")
    return False


MD_RELATIVE_LINK_RE = re.compile(r"\]\(([^)#\s]+)(?:#[^)]*)?\)")
MD_EXTERNAL_LINK_PREFIXES = ("http://", "https://", "mailto:", "file://", "data:")
MD_LINK_TEMPLATE_CHARS = frozenset("*{}$<>")
MD_FENCE_PREFIXES = ("```", "~~~")
MD_INLINE_CODE_RE = re.compile(r"`[^`]+`")


def scan_broken_markdown_relative_links(
    md_path: Path, lines: list[str]
) -> list[tuple[int, str]]:
    """Return `(lineno, target)` hits for relative Markdown links whose target does not exist."""
    hits: list[tuple[int, str]] = []
    in_fence = False
    for lineno, line in enumerate(lines, start=1):
        stripped = line.lstrip()
        if stripped.startswith(MD_FENCE_PREFIXES):
            in_fence = not in_fence
            continue
        if in_fence:
            continue
        cleaned = MD_INLINE_CODE_RE.sub("", line)
        for match in MD_RELATIVE_LINK_RE.finditer(cleaned):
            target = match.group(1)
            if target.startswith(MD_EXTERNAL_LINK_PREFIXES):
                continue
            if any(ch in MD_LINK_TEMPLATE_CHARS for ch in target):
                continue
            if not (md_path.parent / target).resolve().exists():
                hits.append((lineno, target))
    return hits


def _iter_active_markdown_docs(root: Path) -> list[Path]:
    resolved = root.resolve()
    candidates: list[Path] = []
    candidates.extend(resolved.glob("*.md"))
    for subdir in ("docs", "docs/design"):
        sub_path = resolved / subdir
        if sub_path.is_dir():
            candidates.extend(sub_path.glob("*.md"))
    crates_dir = resolved / "crates"
    if crates_dir.is_dir():
        candidates.extend(crates_dir.glob("*/README.md"))
    return sorted({p for p in candidates if p.is_file() and not p.name.startswith(".")})


def run_markdown_relative_link_check(root: Path = REPO_ROOT) -> bool:
    """Flag broken relative file links in active root, `docs/`, `docs/design/`, and crate READMEs."""
    name = "Markdown: broken relative links in active docs"
    print(f"=== {name} ===")
    resolved_root = root.resolve()
    hits: list[str] = []
    for md_path in _iter_active_markdown_docs(resolved_root):
        lines = _read_lines_or_warn(md_path)
        if lines is None:
            continue
        rel_path = (
            md_path.relative_to(resolved_root)
            if md_path.is_relative_to(resolved_root)
            else md_path
        )
        for lineno, target in scan_broken_markdown_relative_links(md_path, lines):
            hits.append(f"  {rel_path}:{lineno}: broken relative link -> {target}")
    if hits:
        for hit in hits:
            print(hit)
        print(
            "^^^ Update broken relative Markdown links after renaming or modularizing files."
        )
        print(f"FAILED CHECK: {name}")
        return True
    print("  ✓ clean")
    return False


def run_rust_md_hygiene_self_test() -> int:
    """Gate R red/green self-tests for empty Err arms, `&& let Ok`, prod `json!`, and `.md` paths."""
    red_empty_err = [
        "fn f() { match run() { Ok(v) => use_v(v), Err(_err) => {} } }\n",
        "fn f() { match run() { Ok(v) => use_v(v), Err(_e) => (), } }\n",
        "fn f() {\n    match run() {\n        Ok(v) => use_v(v),\n        Err(_err) => {\n            // swallowed\n        }\n    }\n}\n",
    ]
    for snippet in red_empty_err:
        if not scan_empty_err_arm_lines(snippet.splitlines()):
            print(f"❌ Self-test expected Err(_ident) => {{}} failure on:\n{snippet}")
            return 1

    green_empty_err = (
        "fn clean_err() -> Option<u32> {\n"
        '    match std::env::var("KEY") {\n'
        '        Ok(v) => v.parse::<u32>().map(Some).unwrap_or_else(|err| { eprintln!("{err}"); None }),\n'
        "        Err(std::env::VarError::NotPresent) => None,\n"
        "        Err(_bad_utf8) => return None,\n"
        "    }\n"
        "}\n"
    )
    if scan_empty_err_arm_lines(green_empty_err.splitlines()):
        print("❌ Self-test unexpected Err(_ident) => {} hit on non-empty return arm")
        return 1

    red_and_let_ok = [
        "fn f(p: &str) { if p.len() > 1 && let Ok(b) = std::fs::read(p) { use_b(b); } }\n",
        "fn f(s: &str) { if !s.is_empty()\n    && let Ok(v) = serde_json::from_str::<Cfg>(s)\n{\n    use_v(v);\n} }\n",
        "fn f(s: &str) { if cond() && let Ok(e) = apply_value_scrub(s, 0, 1, 1.0, None) { use_e(e); } }\n",
    ]
    for snippet in red_and_let_ok:
        if not scan_and_let_ok_lines(snippet.splitlines()):
            print(f"❌ Self-test expected && let Ok failure on:\n{snippet}")
            return 1

    green_and_let_ok = (
        "fn clean_ecs(q: Query<&Node>, s: &str, rb: &mut Prod) {\n"
        "    if s.len() > 1 && let Ok(node) = q.get(ent) { use_n(node); }\n"
        "    if s.len() > 1 && let Ok(n) = s.parse::<usize>() { use_u(n); }\n"
        "    if s.len() > 1 && let Ok(c) = rb.write_chunk(4) { use_c(c); }\n"
        "    if s.len() > 1 && let Ok(toks) = Lexer::new(s).tokenize() { use_t(toks); }\n"
        "}\n"
    )
    if scan_and_let_ok_lines(green_and_let_ok.splitlines()):
        print(
            "❌ Self-test unexpected && let Ok hit on exempt ECS/ringbuffer/parse snippet"
        )
        return 1

    prod_json_red = (
        "pub fn handler() -> String {\n"
        '    serde_json::json!({ "status": "ok" }).to_string()\n'
        "}\n"
    )
    if not scan_prod_json_object_lines(prod_json_red.splitlines()):
        print("❌ Self-test expected production json!({...}) failure")
        return 1

    prod_json_green = (
        "#[derive(Serialize)]\n"
        "struct Resp { status: &'static str }\n"
        "#[cfg(test)]\n"
        "mod tests {\n"
        "    #[test]\n"
        "    fn t() {\n"
        '        let _v = serde_json::json!({ "status": "ok" });\n'
        "    }\n"
        "}\n"
    )
    if scan_prod_json_object_lines(prod_json_green.splitlines()):
        print("❌ Self-test unexpected json!({...}) hit inside #[cfg(test)] module")
        return 1
    if not _is_rust_prod_src_file(Path("crates/tonalang/src/lib.rs")):
        print(
            "❌ Self-test expected crates/tonalang/src/lib.rs to be treated as prod src"
        )
        return 1
    if _is_rust_prod_src_file(
        Path("crates/tona-studio-wasm/src/bridge_commands/tests.rs")
    ):
        print("❌ Self-test expected tests.rs to be excluded from prod json! check")
        return 1

    bad_home_1 = "/" + "usr/local/corp/" + "home/alice/repo"
    bad_home_2 = "/" + "Users/alice/repo"
    bad_home_3 = "/" + "home/alice/repo"
    bad_win_1 = "C:" + "\\" + "Users" + "\\" + "alice" + "\\" + "repo"
    bad_win_2 = "d:" + "/" + "users" + "/" + "alice/repo"
    bad_file_url = "file://" + "/tmp/foo.rs"
    bad_host = "dev.c.corp.example"
    for bad_line in (
        bad_home_1,
        bad_home_2,
        bad_home_3,
        bad_win_1,
        bad_win_2,
        bad_file_url,
        bad_host,
    ):
        if not scan_markdown_machine_paths(
            Path("BRIEFING.md"), [f"- Path: {bad_line}"]
        ):
            print(f"❌ Self-test expected Markdown machine-path failure on: {bad_line}")
            return 1
    if scan_markdown_machine_paths(Path("AGENTS.md"), [f"Never commit {bad_home_1}"]):
        print("❌ Self-test expected AGENTS.md rule-citation line to be exempt")
        return 1
    if scan_markdown_machine_paths(
        Path("BRIEFING.md"), ["- Working dir: . (.agents/ORIGINAL_REQUEST.md)"]
    ):
        print("❌ Self-test unexpected Markdown machine-path hit on repo-relative path")
        return 1
    if "tonarack" in MD_SKIP_DIRS:
        print(
            "❌ Self-test failed: MD_SKIP_DIRS must not skip crates/tonarack/ Markdown files"
        )
        return 1

    import tempfile

    with tempfile.TemporaryDirectory() as tmp_dir:
        tmp_root = Path(tmp_dir)
        docs_dir = tmp_root / "docs"
        docs_dir.mkdir()
        (tmp_root / "present.rs").write_text("// ok\n", encoding="utf-8")
        probe_md = docs_dir / "guide.md"
        red_links = scan_broken_markdown_relative_links(
            probe_md, ["See [broken](../missing.rs) and [ok](../present.rs)."]
        )
        if red_links != [(1, "../missing.rs")]:
            print(f"❌ Self-test expected broken relative link hit, got: {red_links}")
            return 1
        green_links = scan_broken_markdown_relative_links(
            probe_md,
            [
                "See [ok](../present.rs) and [ext](https://example.com/x) and `[code](../missing.rs)`.",
                "```markdown",
                "[fenced](../missing.rs)",
                "```",
            ],
        )
        if green_links:
            print(
                f"❌ Self-test unexpected broken relative link hit on clean doc: {green_links}"
            )
            return 1

    return 0
