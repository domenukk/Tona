#!/usr/bin/env python3
"""Bounded local static file server with COOP/COEP headers for WebAssembly Studio builds."""

from __future__ import annotations

import argparse
import http.server
import io
import mimetypes
import os
import posixpath
import socket
import socketserver
import urllib.parse
from pathlib import Path
from typing import BinaryIO, ClassVar, Final

DEFAULT_BIND_HOST: Final[str] = "127.0.0.1"
DEFAULT_PORT: Final[int] = 8090
REQUEST_QUEUE_SIZE: Final[int] = 128

ENV_WASM_HOST: Final[str] = "TONA_WASM_HOST"
ENV_WASM_PORT: Final[str] = "TONA_WASM_PORT"
ENV_WASM_ROOT: Final[str] = "TONA_WASM_ROOT"

DEFAULT_ROOT_CANDIDATES: Final[tuple[str, ...]] = (
    "tona/build/web",
    "pkg",
)

MIME_JAVASCRIPT: Final[str] = "application/javascript"
MIME_WASM: Final[str] = "application/wasm"
MIME_CSS: Final[str] = "text/css"

HEADER_ACCEPT_ENCODING: Final[str] = "Accept-Encoding"
HEADER_CONTENT_TYPE: Final[str] = "Content-Type"
HEADER_CONTENT_ENCODING: Final[str] = "Content-Encoding"
HEADER_CONTENT_LENGTH: Final[str] = "Content-Length"
HEADER_LAST_MODIFIED: Final[str] = "Last-Modified"
HEADER_VARY: Final[str] = "Vary"
HEADER_COOP: Final[str] = "Cross-Origin-Opener-Policy"
HEADER_COEP: Final[str] = "Cross-Origin-Embedder-Policy"
HEADER_CACHE_CONTROL: Final[str] = "Cache-Control"
HEADER_CONNECTION: Final[str] = "Connection"

ENCODING_GZIP: Final[str] = "gzip"
ENCODING_X_GZIP: Final[str] = "x-gzip"
ENCODING_WILDCARD: Final[str] = "*"
COOP_SAME_ORIGIN: Final[str] = "same-origin"
COEP_REQUIRE_CORP: Final[str] = "require-corp"
CACHE_CONTROL_NO_CACHE: Final[str] = "no-cache, must-revalidate"
CONNECTION_CLOSE: Final[str] = "close"

FAVICON_ROUTE: Final[str] = "/favicon.ico"
INDEX_ROUTES: Final[frozenset[str]] = frozenset({"/", "/index.html"})
FALLBACK_INDEX_FILENAME: Final[str] = "modular_synth.html"
GZIP_SUFFIX: Final[str] = ".gz"

mimetypes.add_type(MIME_JAVASCRIPT, ".js")
mimetypes.add_type(MIME_JAVASCRIPT, ".mjs")
mimetypes.add_type(MIME_WASM, ".wasm")
mimetypes.add_type(MIME_CSS, ".css")


def accepts_gzip_encoding(accept_encoding: str | None) -> bool:
    """Evaluates an RFC 9110 Accept-Encoding header for gzip support, honoring q=0."""
    if not accept_encoding:
        return False
    explicit_gzip_q: float | None = None
    wildcard_q: float | None = None
    for raw_item in accept_encoding.split(","):
        item = raw_item.strip()
        if not item:
            continue
        parts = [segment.strip() for segment in item.split(";")]
        coding = parts[0].lower()
        if not coding:
            continue
        q_value = 1.0
        valid_q = True
        for param in parts[1:]:
            if not param:
                continue
            key, sep, val = param.partition("=")
            if sep and key.strip().lower() == "q":
                try:
                    parsed = float(val.strip())
                except ValueError:
                    valid_q = False
                    break
                if parsed < 0.0 or parsed > 1.0:
                    valid_q = False
                    break
                q_value = parsed
        if not valid_q:
            continue
        if coding in (ENCODING_GZIP, ENCODING_X_GZIP):
            explicit_gzip_q = (
                q_value if explicit_gzip_q is None else max(explicit_gzip_q, q_value)
            )
        elif coding == ENCODING_WILDCARD:
            wildcard_q = q_value if wildcard_q is None else max(wildcard_q, q_value)
    if explicit_gzip_q is not None:
        return explicit_gzip_q > 0.0
    if wildcard_q is not None:
        return wildcard_q > 0.0
    return False


def has_forbidden_path_segment(raw_request_path: str) -> bool:
    """Returns True when a request path contains NULs, backslashes, traversal, or dot-segments."""
    path_only = raw_request_path.split("?", 1)[0].split("#", 1)[0]
    unquoted = urllib.parse.unquote(path_only)
    if "\x00" in unquoted or "\\" in unquoted:
        return True
    for segment in unquoted.split("/"):
        if not segment:
            continue
        if segment.startswith("."):
            return True
    return False


def resolve_default_web_root(cwd: Path | None = None) -> Path:
    """Resolves the narrowest existing web build directory under cwd."""
    base = (cwd or Path.cwd()).resolve()
    for rel in DEFAULT_ROOT_CANDIDATES:
        candidate = (base / rel).resolve()
        if candidate.is_dir():
            return candidate
    return base


def make_handler_class(web_root: Path) -> type[http.server.SimpleHTTPRequestHandler]:
    """Creates a bounded static-file handler anchored to web_root."""
    resolved_root = web_root.resolve()

    class BoundedWasmHandler(http.server.SimpleHTTPRequestHandler):
        """Static file server with COOP/COEP headers, dot-dir denial, and RFC 9110 gzip."""

        extensions_map: ClassVar[dict[str, str]] = {
            **http.server.SimpleHTTPRequestHandler.extensions_map,
            ".js": MIME_JAVASCRIPT,
            ".mjs": MIME_JAVASCRIPT,
            ".wasm": MIME_WASM,
            ".css": MIME_CSS,
        }

        def __init__(
            self,
            request: socket.socket | tuple[bytes, socket.socket],
            client_address: tuple[str, int],
            server: socketserver.BaseServer,
        ) -> None:
            super().__init__(
                request,
                client_address,
                server,
                directory=str(resolved_root),
            )

        def list_directory(self, path: str | os.PathLike[str]) -> io.BytesIO | None:
            self.send_error(http.HTTPStatus.FORBIDDEN, "Directory listing is disabled")
            return None

        def resolve_safe_target(self, raw_path: str) -> Path | None:
            if has_forbidden_path_segment(raw_path):
                return None
            clean_url = raw_path.split("?", 1)[0].split("#", 1)[0]
            unquoted = urllib.parse.unquote(clean_url)
            if unquoted in INDEX_ROUTES:
                index_html = resolved_root / "index.html"
                fallback_html = resolved_root / FALLBACK_INDEX_FILENAME
                if not index_html.is_file() and fallback_html.is_file():
                    unquoted = f"/{FALLBACK_INDEX_FILENAME}"
                elif index_html.is_file():
                    unquoted = "/index.html"
            normalized = posixpath.normpath(unquoted).lstrip("/")
            if normalized in ("", "."):
                return resolved_root
            for part in normalized.split("/"):
                if part.startswith("."):
                    return None
            candidate = (resolved_root / normalized).resolve()
            if not candidate.is_relative_to(resolved_root):
                return None
            rel_parts = candidate.relative_to(resolved_root).parts
            if any(part.startswith(".") for part in rel_parts):
                return None
            return candidate

        def send_head(self) -> io.BytesIO | None:
            clean_route = self.path.split("?", 1)[0].split("#", 1)[0]
            if clean_route == FAVICON_ROUTE:
                self.send_response(http.HTTPStatus.NO_CONTENT)
                self.end_headers()
                return None

            target = self.resolve_safe_target(self.path)
            if target is None:
                self.send_error(http.HTTPStatus.FORBIDDEN, "Forbidden path")
                return None

            if target.is_dir():
                index_file = (target / "index.html").resolve()
                if index_file.is_relative_to(resolved_root) and index_file.is_file():
                    target = index_file
                else:
                    self.send_error(
                        http.HTTPStatus.FORBIDDEN,
                        "Directory listing is disabled",
                    )
                    return None

            if not target.is_file():
                self.send_error(http.HTTPStatus.NOT_FOUND, "File not found")
                return None

            accept_enc = self.headers.get(HEADER_ACCEPT_ENCODING, "")
            gz_candidate = Path(f"{target}{GZIP_SUFFIX}")
            serve_gzip = False
            serve_path = target
            if (
                accepts_gzip_encoding(accept_enc)
                and gz_candidate.is_file()
                and gz_candidate.resolve().is_relative_to(resolved_root)
                and gz_candidate.stat().st_mtime >= target.stat().st_mtime
            ):
                serve_gzip = True
                serve_path = gz_candidate

            try:
                with open(serve_path, "rb") as fh:
                    stat_info = os.fstat(fh.fileno())
                    payload = fh.read()
            except OSError:
                self.send_error(http.HTTPStatus.NOT_FOUND, "File not found")
                return None

            ctype = self.guess_type(str(target))
            self.send_response(http.HTTPStatus.OK)
            self.send_header(HEADER_CONTENT_TYPE, ctype)
            self.send_header(HEADER_VARY, HEADER_ACCEPT_ENCODING)
            if serve_gzip:
                self.send_header(HEADER_CONTENT_ENCODING, ENCODING_GZIP)
            self.send_header(HEADER_CONTENT_LENGTH, str(len(payload)))
            self.send_header(
                HEADER_LAST_MODIFIED, self.date_time_string(stat_info.st_mtime)
            )
            self.end_headers()
            return io.BytesIO(payload)

        def copyfile(self, source: BinaryIO, outputfile: BinaryIO) -> None:
            try:
                super().copyfile(source, outputfile)
            except (BrokenPipeError, ConnectionResetError):
                return

        def end_headers(self) -> None:
            self.send_header(HEADER_COOP, COOP_SAME_ORIGIN)
            self.send_header(HEADER_COEP, COEP_REQUIRE_CORP)
            self.send_header(HEADER_CACHE_CONTROL, CACHE_CONTROL_NO_CACHE)
            self.send_header(HEADER_CONNECTION, CONNECTION_CLOSE)
            super().end_headers()

    return BoundedWasmHandler


class ReusableThreadingTcpServer(socketserver.ThreadingTCPServer):
    """Threaded TCP server with address reuse and bounded listen backlog."""

    allow_reuse_address = True
    daemon_threads = True
    request_queue_size = REQUEST_QUEUE_SIZE


def build_arg_parser() -> argparse.ArgumentParser:
    """Constructs the CLI parser for serve_wasm.py."""
    default_host = (
        os.environ.get(ENV_WASM_HOST, DEFAULT_BIND_HOST).strip() or DEFAULT_BIND_HOST
    )
    default_port = int(os.environ.get(ENV_WASM_PORT, str(DEFAULT_PORT)))
    env_root = os.environ.get(ENV_WASM_ROOT, "").strip()
    default_root = Path(env_root).resolve() if env_root else resolve_default_web_root()

    parser = argparse.ArgumentParser(
        description="Serve Tona WebAssembly assets with COOP/COEP isolation.",
    )
    parser.add_argument(
        "-H",
        "--host",
        default=default_host,
        help=f"Bind address (default: {DEFAULT_BIND_HOST})",
    )
    parser.add_argument(
        "-p",
        "--port",
        type=int,
        default=default_port,
        help=f"Bind TCP port (default: {DEFAULT_PORT})",
    )
    parser.add_argument(
        "-r",
        "--root",
        "--directory",
        dest="root",
        type=Path,
        default=default_root,
        help="Bounded web asset root directory",
    )
    return parser


def main(argv: list[str] | None = None) -> int:
    """Entry point for the local COOP/COEP WebAssembly asset server."""
    args = build_arg_parser().parse_args(argv)
    web_root = args.root.resolve()
    if not web_root.is_dir():
        raise SystemExit(f"Web root directory does not exist: {web_root}")
    handler_cls = make_handler_class(web_root)
    with ReusableThreadingTcpServer((args.host, args.port), handler_cls) as httpd:
        print(f"Serving {web_root} at http://{args.host}:{args.port}")
        try:
            httpd.serve_forever()
        except KeyboardInterrupt:
            return 0
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
