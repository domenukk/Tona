"""Unit tests for `scripts/serve_wasm.py` dual-stack IPv6 and subpath `<base href>` handling."""

from __future__ import annotations

import errno
import gzip
import http.client
from pathlib import Path
import socket
import threading

import pytest
from serve_wasm import (
    create_wasm_http_server,
    format_bind_url_host,
    make_handler_class,
    normalize_bind_host,
    rewrite_subpath_index_base_href,
    select_content_encoding,
)

SAMPLE_FLUTTER_INDEX_HTML = """<!DOCTYPE html>
<html>
<head>
  <base href="/">
  <script src="sw.js"></script>
</head>
<body>ok</body>
</html>
"""


def _start_test_server(
    web_root: Path, host: str
) -> tuple[object, int, threading.Thread]:
    handler_cls = make_handler_class(web_root)
    server = create_wasm_http_server(host, 0, handler_cls)
    port = int(server.server_address[1])
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    return server, port, thread


def test_normalize_and_format_bind_host() -> None:
    assert normalize_bind_host("[::]") == "::"
    assert normalize_bind_host("  [::1] ") == "::1"
    assert normalize_bind_host("0.0.0.0") == "0.0.0.0"
    assert format_bind_url_host("::") == "[::]"
    assert format_bind_url_host("[::]") == "[::]"
    assert format_bind_url_host("127.0.0.1") == "127.0.0.1"


def test_rewrite_subpath_index_base_href_scopes_only_subdirectories(
    tmp_path: Path,
) -> None:
    root_index = tmp_path / "index.html"
    sub_dir = tmp_path / "tona" / "build" / "web"
    sub_dir.mkdir(parents=True)
    sub_index = sub_dir / "index.html"
    raw = SAMPLE_FLUTTER_INDEX_HTML.encode("utf-8")

    assert rewrite_subpath_index_base_href(raw, root_index, tmp_path) == raw
    rewritten = rewrite_subpath_index_base_href(raw, sub_index, tmp_path)
    assert b'<base href="/tona/build/web/">' in rewritten
    assert b'<base href="/">' not in rewritten


def test_subpath_redirect_and_base_href_rewrite_bypass_stale_gzip(
    tmp_path: Path,
) -> None:
    (tmp_path / "index.html").write_text(SAMPLE_FLUTTER_INDEX_HTML, encoding="utf-8")
    sub_dir = tmp_path / "tona" / "build" / "web"
    sub_dir.mkdir(parents=True)
    sub_index = sub_dir / "index.html"
    sub_index.write_text(SAMPLE_FLUTTER_INDEX_HTML, encoding="utf-8")
    (sub_dir / "index.html.gz").write_bytes(
        gzip.compress(SAMPLE_FLUTTER_INDEX_HTML.encode("utf-8"))
    )
    (tmp_path / "empty_dir").mkdir()

    server, port, thread = _start_test_server(tmp_path, "127.0.0.1")
    try:
        conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        try:
            # Missing trailing slash redirects to slash with query preserved.
            conn.request("GET", "/tona/build/web?room=abc")
            resp = conn.getresponse()
            resp.read()
            assert resp.status == 301
            assert resp.getheader("Location") == "/tona/build/web/?room=abc"

            # Subdirectory index rewrites <base href="/"> even with Accept-Encoding: gzip.
            conn.request(
                "GET",
                "/tona/build/web/",
                headers={"Accept-Encoding": "gzip"},
            )
            resp = conn.getresponse()
            body = resp.read()
            assert resp.status == 200
            assert resp.getheader("Content-Encoding") is None
            assert b'<base href="/tona/build/web/">' in body
            assert b'<base href="/">' not in body

            # Root index preserves <base href="/"> verbatim and carries COOP/COEP/CORP/nosniff headers.
            conn.request("GET", "/")
            resp = conn.getresponse()
            root_body = resp.read()
            assert resp.status == 200
            assert resp.getheader("Cross-Origin-Opener-Policy") == "same-origin"
            assert resp.getheader("Cross-Origin-Embedder-Policy") == "require-corp"
            assert resp.getheader("Cross-Origin-Resource-Policy") == "same-origin"
            assert resp.getheader("X-Content-Type-Options") == "nosniff"
            assert b'<base href="/">' in root_body

            # Missing favicon.ico returns 204; present favicon.ico is served with 200.
            conn.request("GET", "/favicon.ico")
            resp = conn.getresponse()
            resp.read()
            assert resp.status == 204

            ico_payload = b"\x00\x00\x01\x00\x00\x00"
            (tmp_path / "favicon.ico").write_bytes(ico_payload)
            conn.request("GET", "/favicon.ico")
            resp = conn.getresponse()
            assert resp.status == 200
            assert resp.read() == ico_payload

            # Directory without index.html remains 403 Forbidden.
            conn.request("GET", "/empty_dir")
            resp = conn.getresponse()
            resp.read()
            assert resp.status == 403
        finally:
            conn.close()
    finally:
        server.shutdown()
        server.server_close()
        thread.join(timeout=5)


@pytest.mark.parametrize("bind_host", ["::", "[::]"])
def test_dual_stack_ipv6_listener_accepts_both_ipv6_and_ipv4(
    tmp_path: Path, bind_host: str
) -> None:
    (tmp_path / "index.html").write_text("dual-stack-ok", encoding="utf-8")
    server, port, thread = _start_test_server(tmp_path, bind_host)
    try:
        for connect_host in ("::1", "127.0.0.1"):
            conn = http.client.HTTPConnection(connect_host, port, timeout=5)
            try:
                conn.request("GET", "/")
                resp = conn.getresponse()
                body = resp.read()
                assert resp.status == 200
                assert body == b"dual-stack-ok"
            finally:
                conn.close()
    finally:
        server.shutdown()
        server.server_close()
        thread.join(timeout=5)


def test_dual_stack_ipv6_port_zero_falls_back_when_ephemeral_range_exhausted(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    (tmp_path / "index.html").write_text("fallback-dual-stack-ok", encoding="utf-8")
    real_bind = socket.socket.bind

    def bind_rejecting_ephemeral_zero(
        sock: socket.socket, address: tuple[object, ...]
    ) -> None:
        if sock.family == socket.AF_INET6 and int(address[1]) == 0:
            raise OSError(errno.EADDRINUSE, "Address already in use")
        real_bind(sock, address)

    monkeypatch.setattr(socket.socket, "bind", bind_rejecting_ephemeral_zero)
    server, port, thread = _start_test_server(tmp_path, "::")
    try:
        assert 10_000 <= port < 32_768
        for connect_host in ("::1", "127.0.0.1"):
            conn = http.client.HTTPConnection(connect_host, port, timeout=5)
            try:
                conn.request("GET", "/")
                resp = conn.getresponse()
                body = resp.read()
                assert resp.status == 200
                assert body == b"fallback-dual-stack-ok"
            finally:
                conn.close()
    finally:
        server.shutdown()
        server.server_close()
        thread.join(timeout=5)


def test_brotli_and_gzip_sidecar_negotiation(tmp_path: Path) -> None:
    assert (
        select_content_encoding("gzip, deflate, br", has_brotli=True, has_gzip=True)
        == "br"
    )
    assert (
        select_content_encoding("gzip;q=1.0, br;q=0.5", has_brotli=True, has_gzip=True)
        == "gzip"
    )
    assert (
        select_content_encoding("br;q=0, gzip;q=0.8", has_brotli=True, has_gzip=True)
        == "gzip"
    )
    assert (
        select_content_encoding("br;q=0, gzip;q=0", has_brotli=True, has_gzip=True)
        is None
    )
    assert (
        select_content_encoding("br;q=nan, br;q=0.5", has_brotli=True, has_gzip=False)
        == "br"
    )
    assert (
        select_content_encoding("br;q=inf, gzip;q=0.4", has_brotli=True, has_gzip=True)
        == "gzip"
    )

    raw_wasm = b"\x00asm\x01\x00\x00\x00raw-payload"
    gz_wasm = gzip.compress(raw_wasm)
    br_wasm = b"\x0b\x02\x80br-payload"
    (tmp_path / "engine.wasm").write_bytes(raw_wasm)
    (tmp_path / "engine.wasm.gz").write_bytes(gz_wasm)
    (tmp_path / "engine.wasm.br").write_bytes(br_wasm)

    server, port, thread = _start_test_server(tmp_path, "127.0.0.1")
    try:
        conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        try:
            conn.request("GET", "/engine.wasm", headers={"Accept-Encoding": "gzip, br"})
            resp = conn.getresponse()
            assert resp.status == 200
            assert resp.getheader("Content-Encoding") == "br"
            assert resp.read() == br_wasm

            conn.request(
                "GET",
                "/engine.wasm",
                headers={"Accept-Encoding": "gzip;q=1.0, br;q=0.5"},
            )
            resp = conn.getresponse()
            assert resp.status == 200
            assert resp.getheader("Content-Encoding") == "gzip"
            assert resp.read() == gz_wasm

            conn.request(
                "GET", "/engine.wasm", headers={"Accept-Encoding": "br;q=0, gzip;q=0"}
            )
            resp = conn.getresponse()
            assert resp.status == 200
            assert resp.getheader("Content-Encoding") is None
            assert resp.read() == raw_wasm

            # Symlinked .br / .gz sidecars must never be served.
            secret = tmp_path / "secret.bin"
            secret.write_bytes(b"secret-sidecar-target")
            sym_asset = tmp_path / "sym.wasm"
            sym_asset.write_bytes(raw_wasm)
            (tmp_path / "sym.wasm.br").symlink_to(secret)
            (tmp_path / "sym.wasm.gz").symlink_to(secret)
            conn.request("GET", "/sym.wasm", headers={"Accept-Encoding": "br, gzip"})
            resp = conn.getresponse()
            assert resp.status == 200
            assert resp.getheader("Content-Encoding") is None
            assert resp.read() == raw_wasm
        finally:
            conn.close()
    finally:
        server.shutdown()
        server.server_close()
        thread.join(timeout=5)
