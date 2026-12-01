#!/usr/bin/env python3
"""Dart Studio UI hygiene checks extracted from `scripts/lint_hygiene.py`.

Enforces:
- Multi-line hidden widget anti-slop (`SizedBox.shrink(child:)`, `0x0`, `Opacity(0)`, `FittedBox`)
- `TextStyle(...)` `FontFeature.tabularFigures()`
- `Border.all(..., width: 0.8)` & `BorderSide(..., width: ...)` hairline borders
- `shrinkWrap` buttons, bordered dialogs/menus, and canonical `5.0`/`10.0` radii
- Daylight contrast luminance thresholds (`> 0.45` background, `> 0.35` accents)
- `TonaZeroLatencyTap` enforcement: no `InkWell`, `GestureDetector`, or `InkResponse`
  combining top-level `onDoubleTap:` with `onTap:` / `onTapDown:` / `onTapUp:`
- `Dart: bare dynamic type escape` enforcement: bans bare `dynamic` outside standard
  `dart:convert` JSON container type arguments in `tona/lib/`
"""

from __future__ import annotations

import re
import tempfile
from collections.abc import Callable
from pathlib import Path

DART_DIRS = [
    "tona/lib/",
    "tona/test/",
]
DART_EXTS = {".dart"}

SourceFilesFn = Callable[[list[str], set[str]], list[Path]]

TAP_CONFLICT_ARGS = frozenset({"onTap", "onTapDown", "onTapUp"})
GESTURE_WIDGET_TOKENS = ("InkWell(", "GestureDetector(", "InkResponse(")


def _skip_dart_string_or_comment(src: str, i: int) -> int | None:
    """If `src[i]` starts a Dart comment or string literal, return index past its end."""
    n = len(src)
    c = src[i]
    if c == "/" and i + 1 < n:
        if src[i + 1] == "/":
            nl = src.find("\n", i + 2)
            return n if nl == -1 else nl + 1
        if src[i + 1] == "*":
            end_c = src.find("*/", i + 2)
            return n if end_c == -1 else end_c + 2
    raw = False
    if (
        c == "r"
        and i + 1 < n
        and src[i + 1] in ('"', "'")
        and (i == 0 or not (src[i - 1].isalnum() or src[i - 1] == "_"))
    ):
        raw = True
        i += 1
        c = src[i]
    if c in ('"', "'"):
        quote = c * 3 if src[i : i + 3] == c * 3 else c
        i += len(quote)
        while i < n:
            if not raw and src[i] == "\\":
                i += 2
            elif src.startswith(quote, i):
                return i + len(quote)
            else:
                i += 1
        return n
    return None


def _iter_balanced_calls(content: str, token: str):
    """Yield `(pos, call_text)` for each non-comment call matching `token` in `content`."""
    idx, tlen, n = 0, len(token), len(content)
    while (pos := content.find(token, idx)) != -1:
        if pos > 0 and (content[pos - 1].isalnum() or content[pos - 1] == "_"):
            idx = pos + tlen
            continue
        line_start = content.rfind("\n", 0, pos) + 1
        if content[line_start:pos].lstrip().startswith("//"):
            idx = pos + tlen
            continue
        depth, end = 1, pos + tlen
        while end < n and depth > 0:
            skip_end = _skip_dart_string_or_comment(content, end)
            if skip_end is not None:
                end = skip_end
                continue
            if content[end] == "(":
                depth += 1
            elif content[end] == ")":
                depth -= 1
            end += 1
        yield pos, content[pos:end]
        idx = pos + tlen


def _top_level_named_args(call_body: str) -> set[str]:
    """Return top-level named argument identifiers (`foo:`) passed directly to `call_body`."""
    open_paren = call_body.find("(")
    if open_paren == -1:
        return set()
    names: set[str] = set()
    depth = 1
    at_arg_start = True
    i = open_paren + 1
    n = len(call_body)
    while i < n and depth > 0:
        if call_body[i].isspace():
            i += 1
            continue
        nxt = _skip_dart_string_or_comment(call_body, i)
        if nxt is not None:
            if call_body[i] != "/":
                at_arg_start = False
            i = nxt
            continue
        c = call_body[i]
        if c in "([{":
            depth += 1
            at_arg_start = False
            i += 1
            continue
        if c in ")]}":
            depth -= 1
            i += 1
            continue
        if depth == 1 and c == ",":
            at_arg_start = True
            i += 1
            continue
        if depth == 1 and at_arg_start and (c.isalpha() or c == "_"):
            j = i + 1
            while j < n and (call_body[j].isalnum() or call_body[j] == "_"):
                j += 1
            k = j
            while k < n and call_body[k].isspace():
                k += 1
            if k < n and call_body[k] == ":":
                names.add(call_body[i:j])
            at_arg_start = False
            i = j
            continue
        at_arg_start = False
        i += 1
    return names


def check_dart_multiline_anti_slop(source_files_fn: SourceFilesFn) -> bool:
    """Flag multi-line SizedBox.shrink(child:), 0x0 boxes, or Opacity(opacity: 0.0) in lib/."""
    print("=== Dart UI Anti-Slop: Multi-line hidden widget stubs ===")
    patterns = [
        (
            re.compile(r"SizedBox\.shrink\(\s*child\s*:", re.M),
            "SizedBox.shrink(child: ...)",
        ),
        (
            re.compile(
                r"width:\s*0(?:\.0)?\s*,\s*height:\s*0|height:\s*0(?:\.0)?\s*,\s*child\s*:",
                re.M,
            ),
            "0x0 / height: 0 widget wrapper",
        ),
        (
            re.compile(r"Opacity\(\s*opacity:\s*0(?:\.0*)?(?![.0-9])", re.M),
            "Opacity(opacity: 0.0)",
        ),
        (
            re.compile(r"\bFittedBox\b", re.M),
            "FittedBox text-downscaling wrapper (banned in tona/lib/)",
        ),
    ]
    hits: list[str] = []
    for path in source_files_fn(["tona/lib/"], DART_EXTS):
        try:
            content = path.read_text(errors="replace")
        except OSError:
            continue
        for regex, label in patterns:
            for match in regex.finditer(content):
                lineno = content.count("\n", 0, match.start()) + 1
                hits.append(f"  {path}:{lineno}: {label}")
    if hits:
        for hit in hits:
            print(hit)
        print("^^^ Hidden test-gaming widget wrappers are banned in tona/lib/.")
        return True
    print("  ✓ clean")
    return False


def check_dart_tabular_figures(source_files_fn: SourceFilesFn) -> bool:
    """Ensure every TextStyle(...) constructor in tona/lib/ has FontFeature.tabularFigures()."""
    print("=== Dart UI Typography: TextStyle(...) FontFeature.tabularFigures() ===")
    hits: list[str] = []
    for path in source_files_fn(["tona/lib/"], DART_EXTS):
        try:
            content = path.read_text(errors="replace")
        except OSError:
            continue
        for pos, body in _iter_balanced_calls(content, "TextStyle("):
            if "tabularFigures" not in body:
                ln = content.count("\n", 0, pos) + 1
                hits.append(f"  {path}:{ln}: TextStyle(...) missing tabularFigures()")
    for hit in hits:
        print(hit)
    if not hits:
        print("  ✓ clean")
    return bool(hits)


def check_dart_hairline_borders(source_files_fn: SourceFilesFn) -> bool:
    """Ensure every Border.all(...) and BorderSide(...) in tona/lib/ has explicit hairline width."""
    print(
        "=== Dart UI Borders: Border.all(...) & BorderSide(...) explicit hairline width ==="
    )
    hits: list[str] = []
    for path in source_files_fn(["tona/lib/"], DART_EXTS):
        try:
            content = path.read_text(errors="replace")
        except OSError:
            continue
        for pos, body in _iter_balanced_calls(content, "Border.all("):
            if "width:" not in body or "0.8" not in body:
                ln = content.count("\n", 0, pos) + 1
                hits.append(f"  {path}:{ln}: Border.all(...) missing width: 0.8")
        for pos, body in _iter_balanced_calls(content, "BorderSide("):
            if "width:" not in body:
                ln = content.count("\n", 0, pos) + 1
                hits.append(f"  {path}:{ln}: BorderSide(...) missing width:")
    for hit in hits:
        print(hit)
    if not hits:
        print("  ✓ clean")
    return bool(hits)


def check_dart_buttons_dialogs_and_radii(source_files_fn: SourceFilesFn) -> bool:
    """Ensure shrinkWrap buttons, bordered dialogs/menus, and double BorderRadius.circular in tona/lib/."""
    print(
        "=== Dart UI Controls: shrinkWrap buttons, bordered dialogs/menus & double radii ==="
    )
    int_radius_re = re.compile(r"BorderRadius\.circular\(\s*\d+\s*,?\s*\)")
    hits: list[str] = []
    for path in source_files_fn(["tona/lib/"], DART_EXTS):
        try:
            content = path.read_text(errors="replace")
        except OSError:
            continue
        for tok in ("ElevatedButton(", "TextButton(", "OutlinedButton("):
            for pos, body in _iter_balanced_calls(content, tok):
                if "shrinkWrap" not in body or "RoundedRectangleBorder" not in body:
                    ln = content.count("\n", 0, pos) + 1
                    hits.append(
                        f"  {path}:{ln}: {tok}...) missing shrinkWrap or RoundedRectangleBorder"
                    )
        for pos, body in _iter_balanced_calls(content, "Switch("):
            if (
                "shrinkWrap" not in body
                or "activeTrackColor:" not in body
                or "inactiveThumbColor:" not in body
                or "inactiveTrackColor:" not in body
            ):
                ln = content.count("\n", 0, pos) + 1
                hits.append(
                    f"  {path}:{ln}: Switch(...) missing shrinkWrap or track/thumb colors"
                )
        for tok in (
            "Dialog(",
            "AlertDialog(",
            "PopupMenuButton<String>(",
            "PopupMenuButton(",
        ):
            for pos, body in _iter_balanced_calls(content, tok):
                if "RoundedRectangleBorder" not in body or "BorderSide(" not in body:
                    ln = content.count("\n", 0, pos) + 1
                    hits.append(
                        f"  {path}:{ln}: {tok}...) missing RoundedRectangleBorder or BorderSide("
                    )
                elif tok in ("Dialog(", "AlertDialog(") and "10.0" not in body:
                    ln = content.count("\n", 0, pos) + 1
                    hits.append(
                        f"  {path}:{ln}: {tok}...) missing canonical 10.0 radius"
                    )
        for pos, body in _iter_balanced_calls(content, "BorderRadius.circular("):
            if int_radius_re.search(body):
                ln = content.count("\n", 0, pos) + 1
                hits.append(f"  {path}:{ln}: {body} uses bare integer literal")
            elif "4.0" in body or "3.5" in body or "3.0" in body or "8.0" in body:
                ln = content.count("\n", 0, pos) + 1
                hits.append(
                    f"  {path}:{ln}: {body} uses non-canonical 4.0/3.5/3.0/8.0 radius (use 5.0 or 10.0)"
                )
    for hit in hits:
        print(hit)
    if not hits:
        print("  ✓ clean")
    return bool(hits)


def check_dart_daylight_luminance(source_files_fn: SourceFilesFn) -> bool:
    """Ban legacy > 0.5 or background > 0.4 luminance thresholds in tona/lib/."""
    print(
        "=== Dart UI Daylight Contrast: no legacy computeLuminance() > 0.5 / background > 0.4 ==="
    )
    legacy_lum_re = re.compile(
        r"computeLuminance\(\)\s*>\s*0\.5\b|background\.computeLuminance\(\)\s*>\s*0\.40?\b"
    )
    hits: list[str] = []
    for path in source_files_fn(["tona/lib/"], DART_EXTS):
        try:
            content = path.read_text(errors="replace")
        except OSError:
            continue
        for match in legacy_lum_re.finditer(content):
            ln = content.count("\n", 0, match.start()) + 1
            hits.append(
                f"  {path}:{ln}: legacy luminance threshold `{match.group(0)}` (use > 0.45 for background, > 0.35 for accents)"
            )
    for hit in hits:
        print(hit)
    if not hits:
        print("  ✓ clean")
    return bool(hits)


def check_dart_zero_latency_tap(source_files_fn: SourceFilesFn) -> bool:
    """Ban combining top-level onDoubleTap: with onTap:/onTapDown:/onTapUp: on InkWell/GestureDetector/InkResponse."""
    print(
        "=== Dart UI Gestures: TonaZeroLatencyTap (no dual onDoubleTap + onTap* arena delay) ==="
    )
    hits: list[str] = []
    for path in source_files_fn(["tona/lib/"], DART_EXTS):
        try:
            content = path.read_text(errors="replace")
        except OSError:
            continue
        for tok in GESTURE_WIDGET_TOKENS:
            for pos, body in _iter_balanced_calls(content, tok):
                args = _top_level_named_args(body)
                conflicts = sorted(args & TAP_CONFLICT_ARGS)
                if "onDoubleTap" in args and conflicts:
                    ln = content.count("\n", 0, pos) + 1
                    joined = ", ".join(conflicts)
                    hits.append(
                        f"  {path}:{ln}: {tok}...) combines onDoubleTap with {joined} (use TonaZeroLatencyTap)"
                    )
    for hit in hits:
        print(hit)
    if hits:
        print(
            "^^^ Combining onDoubleTap with onTap/onTapDown/onTapUp on Flutter's InkWell/"
            "GestureDetector/InkResponse adds ~300 ms single-tap arena latency. Use TonaZeroLatencyTap."
        )
        return True
    print("  ✓ clean")
    return False


def run_dart_zero_latency_tap_self_test() -> int:
    """Gate R red/green self-test for `check_dart_zero_latency_tap`."""
    import contextlib
    import io

    red_cases = [
        "final w = GestureDetector(onTap: a, onDoubleTap: b, child: c);\n",
        "final w = InkWell(onTapDown: a, child: Text(')'), onDoubleTap: b);\n",
        "final w = InkResponse(onDoubleTap: b, onTapUp: a);\n",
    ]
    green_cases = [
        "final w = TonaZeroLatencyTap(onTap: a, onDoubleTap: b, child: c);\n",
        "final w = GestureDetector(onTap: a, child: GestureDetector(onDoubleTap: b));\n",
        "final w = InkWell(onDoubleTap: cond ? onTap : fallback, child: c);\n",
        "// GestureDetector(onTap: a, onDoubleTap: b)\n",
    ]
    with tempfile.TemporaryDirectory() as tmp_dir:
        sample = Path(tmp_dir) / "sample.dart"
        mock_files: SourceFilesFn = lambda _dirs, _exts: [sample]
        for snippet in red_cases:
            sample.write_text(snippet, encoding="utf-8")
            with contextlib.redirect_stdout(io.StringIO()):
                flagged = check_dart_zero_latency_tap(mock_files)
            if not flagged:
                print(f"❌ Dart zero-latency tap self-test missed red case:\n{snippet}")
                return 1
        for snippet in green_cases:
            sample.write_text(snippet, encoding="utf-8")
            with contextlib.redirect_stdout(io.StringIO()):
                flagged = check_dart_zero_latency_tap(mock_files)
            if flagged:
                print(
                    f"❌ Dart zero-latency tap self-test false positive on:\n{snippet}"
                )
                return 1
    return 0


DART_ALLOWED_JSON_DYNAMIC_RE = re.compile(
    r"\bMap\s*<\s*(?:String|Object\?)\s*,\s*dynamic\s*>"
    r"|\b(?:List|Iterable|Set)\s*<\s*dynamic\s*>"
    r"|(?<![A-Za-z0-9_$])<\s*(?:String|Object\?)\s*,\s*dynamic\s*>(?=\s*\{)"
    r"|(?<![A-Za-z0-9_$])<\s*dynamic\s*>(?=\s*[\[\{])"
)
DART_BARE_DYNAMIC_WORD_RE = re.compile(r"\bdynamic\b")


def _strip_dart_comments_and_strings(src: str) -> str:
    """Replace Dart comments and string literal text with spaces, preserving newlines and `${...}` code."""
    out: list[str] = []
    n = len(src)

    def _scan_code(i: int, stop_on_brace: bool) -> int:
        brace_depth = 1 if stop_on_brace else 0
        while i < n:
            c = src[i]
            if c == "/" and i + 1 < n and src[i + 1] in ("/", "*"):
                nxt = _skip_dart_string_or_comment(src, i)
                if nxt is None:
                    raise ValueError(f"Expected Dart comment token at offset {i}")
                for ch in src[i:nxt]:
                    out.append("\n" if ch == "\n" else " ")
                i = nxt
                continue
            raw = (
                c == "r"
                and i + 1 < n
                and src[i + 1] in ('"', "'")
                and (i == 0 or not (src[i - 1].isalnum() or src[i - 1] == "_"))
            )
            if raw or c in ('"', "'"):
                if raw:
                    out.append(" ")
                    i += 1
                    c = src[i]
                quote = c * 3 if src[i : i + 3] == c * 3 else c
                out.append(" " * len(quote))
                i += len(quote)
                while i < n:
                    if not raw and src[i] == "\\":
                        for ch in src[i : min(i + 2, n)]:
                            out.append("\n" if ch == "\n" else " ")
                        i = min(i + 2, n)
                    elif src.startswith(quote, i):
                        out.append(" " * len(quote))
                        i += len(quote)
                        break
                    elif not raw and src[i : i + 2] == "${":
                        out.append("  ")
                        i = _scan_code(i + 2, stop_on_brace=True)
                    else:
                        out.append("\n" if src[i] == "\n" else " ")
                        i += 1
                continue
            if stop_on_brace:
                if c == "{":
                    brace_depth += 1
                elif c == "}":
                    brace_depth -= 1
                    if brace_depth == 0:
                        out.append(" ")
                        return i + 1
            out.append(c)
            i += 1
        return i

    _scan_code(0, stop_on_brace=False)
    return "".join(out)


def check_dart_bare_dynamic(source_files_fn: SourceFilesFn) -> bool:
    """Ban bare `dynamic` type escapes in `tona/lib/` outside standard `dart:convert` JSON containers."""
    print("=== Dart: bare dynamic type escape ===")
    hits: list[str] = []
    for path in source_files_fn(["tona/lib/"], DART_EXTS):
        try:
            content = path.read_text(errors="replace")
        except OSError:
            continue
        lines = content.splitlines()
        cleaned = _strip_dart_comments_and_strings(content)
        masked = DART_ALLOWED_JSON_DYNAMIC_RE.sub(
            lambda m: "".join("\n" if ch == "\n" else " " for ch in m.group(0)),
            cleaned,
        )
        seen_lines: set[int] = set()
        for match in DART_BARE_DYNAMIC_WORD_RE.finditer(masked):
            ln = content.count("\n", 0, match.start()) + 1
            if ln in seen_lines:
                continue
            seen_lines.add(ln)
            line_text = lines[ln - 1].strip() if ln <= len(lines) else "dynamic"
            hits.append(f"  {path}:{ln}: {line_text}")
    if hits:
        for hit in hits:
            print(hit)
        print(
            "^^^ Bare `dynamic` type escapes are banned in tona/lib/ (AGENTS.md §4, §6.4). "
            "Use the exact Dart domain type/enum or `Object?` with safe `is`/`switch` pattern matching."
        )
        print("FAILED CHECK: Dart: bare dynamic type escape")
        return True
    print("  ✓ clean")
    return False


def run_dart_bare_dynamic_self_test() -> int:
    """Gate R red/green self-test for `check_dart_bare_dynamic`."""
    import contextlib
    import io

    red_cases = [
        "final name = (preset as dynamic).name;\n",
        "final dynamic leak = preset;\n",
        "void bindCustomShortcut(String chord, dynamic action) {}\n",
        "final list = raw.map((dynamic e) => e.toString()).toList();\n",
        "void listen(void Function(dynamic) onData) {}\n",
        "Future<dynamic> fetchJson() async => null;\n",
        "Stream<dynamic> get onMessage => ctrl.stream;\n",
        "final notifier = ValueNotifier<dynamic>(null);\n",
        'final interpolated = "bad ${(preset as dynamic).name}";\n',
    ]
    green_cases = [
        "Map<String, dynamic> toJson() => <String, dynamic>{'ok': true};\n",
        "Map<Object?, dynamic> raw = <Object?, dynamic>{};\n",
        "List<dynamic> items = const <dynamic>[];\n",
        "Iterable<dynamic> seq = items; Set<dynamic> tags = <dynamic>{};\n",
        "// (preset as dynamic).name and final dynamic leak = preset;\n",
        "/* Future<dynamic> Stream<dynamic> ValueNotifier<dynamic> */\n",
        "const literal = 'final dynamic leak = (preset as dynamic).name;';\n",
        'const rawStr = r"bad ${(preset as dynamic).name}";\n',
        "final int dynamicCount = 4; final bool isDynamic = true;\n",
    ]
    with tempfile.TemporaryDirectory() as tmp_dir:
        sample = Path(tmp_dir) / "sample.dart"
        mock_files: SourceFilesFn = lambda _dirs, _exts: [sample]
        for snippet in red_cases:
            sample.write_text(snippet, encoding="utf-8")
            with contextlib.redirect_stdout(io.StringIO()):
                flagged = check_dart_bare_dynamic(mock_files)
            if not flagged:
                print(f"❌ Dart bare dynamic self-test missed red case:\n{snippet}")
                return 1
        for snippet in green_cases:
            sample.write_text(snippet, encoding="utf-8")
            with contextlib.redirect_stdout(io.StringIO()):
                flagged = check_dart_bare_dynamic(mock_files)
            if flagged:
                print(f"❌ Dart bare dynamic self-test false positive on:\n{snippet}")
                return 1
    return 0
