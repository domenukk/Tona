"""Gate R unit tests for `find_unsafe.py` (private unsafe fns, unsafe extern blocks, and block isolation)."""

from __future__ import annotations

from pathlib import Path
import tempfile

import find_unsafe


def _scan_snippet(code: str) -> tuple[int, list[str]]:
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "probe.rs"
        path.write_text(code, encoding="utf-8")
        return find_unsafe.scan_file(path, ignore_safe=True)


def test_catches_undocumented_private_unsafe_fn_and_unsafe_extern_block() -> None:
    total, undoc = _scan_snippet(
        "unsafe fn helper(p: *const u8) -> u8 { 0 }\n"
        'unsafe extern "C" {\n'
        "    fn c_sym();\n"
        "}\n"
    )
    assert total == 2
    assert len(undoc) == 2


def test_outer_fn_safety_doc_does_not_excuse_inner_undocumented_unsafe_block() -> None:
    total, undoc = _scan_snippet(
        "/// # Safety\n"
        "/// Caller guarantees `p` is valid.\n"
        "pub unsafe fn outer(p: *const u8) -> u8 {\n"
        "    if !p.is_null() {\n"
        "        unsafe { *p }\n"
        "    } else {\n"
        "        0\n"
        "    }\n"
        "}\n"
    )
    assert total == 2
    assert len(undoc) == 1
    assert "unsafe { *p }" in undoc[0]


def test_string_literal_safety_token_and_empty_safety_comment_are_rejected() -> None:
    total, undoc = _scan_snippet(
        'fn bad_str(p: *const u8) { unsafe { let _s = "SAFETY: fake"; } }\n'
        "// SAFETY:\n"
        "fn empty_reason(p: *const u8) { unsafe { core::ptr::read_volatile(p); } }\n"
    )
    assert total == 2
    assert len(undoc) == 2


def test_documented_multiline_statement_and_fn_ptr_types_pass() -> None:
    total, undoc = _scan_snippet(
        "struct Vtbl {\n"
        '    cb: unsafe extern "system" fn(*mut core::ffi::c_void) -> i32,\n'
        "}\n"
        "fn ok_multi(pid: i32) -> bool {\n"
        "    // SAFETY: `kill(pid, 0)` probes process existence without sending a signal.\n"
        "    pid == 0\n"
        "        || (unsafe { pid > 0 })\n"
        "}\n"
    )
    assert total == 1
    assert undoc == []
