#!/usr/bin/env python3
"""Bounded local static file server with COOP/COEP headers for WebAssembly Studio builds."""

from __future__ import annotations

import argparse
import errno
import http.server
import io
import ipaddress
import math
import mimetypes
import os
import posixpath
import socket
import socketserver
import sys
import urllib.parse
from pathlib import Path
from typing import BinaryIO, ClassVar, Final

DEFAULT_BIND_HOST: Final[str] = "127.0.0.1"
DEFAULT_PORT: Final[int] = 8090
REQUEST_QUEUE_SIZE: Final[int] = 128
NON_EPHEMERAL_PORT_MIN: Final[int] = 10_000
NON_EPHEMERAL_PORT_SPAN: Final[int] = 22_768
PID_PORT_STRIDE: Final[int] = 97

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
HEADER_LOCATION: Final[str] = "Location"
HEADER_VARY: Final[str] = "Vary"
HEADER_COOP: Final[str] = "Cross-Origin-Opener-Policy"
HEADER_COEP: Final[str] = "Cross-Origin-Embedder-Policy"
HEADER_CORP: Final[str] = "Cross-Origin-Resource-Policy"
HEADER_NOSNIFF: Final[str] = "X-Content-Type-Options"
HEADER_CACHE_CONTROL: Final[str] = "Cache-Control"
HEADER_CONNECTION: Final[str] = "Connection"

ENCODING_BROTLI: Final[str] = "br"
ENCODING_GZIP: Final[str] = "gzip"
ENCODING_X_GZIP: Final[str] = "x-gzip"
ENCODING_WILDCARD: Final[str] = "*"
COOP_SAME_ORIGIN: Final[str] = "same-origin"
COEP_REQUIRE_CORP: Final[str] = "require-corp"
CORP_SAME_ORIGIN: Final[str] = "same-origin"
NOSNIFF_VALUE: Final[str] = "nosniff"
CACHE_CONTROL_NO_CACHE: Final[str] = "no-cache, must-revalidate"
CONNECTION_CLOSE: Final[str] = "close"

FAVICON_ROUTE: Final[str] = "/favicon.ico"
INDEX_FILENAME: Final[str] = "index.html"
INDEX_ROUTES: Final[frozenset[str]] = frozenset({"/", f"/{INDEX_FILENAME}"})
FALLBACK_INDEX_FILENAME: Final[str] = "modular_synth.html"
BROTLI_SUFFIX: Final[str] = ".br"
GZIP_SUFFIX: Final[str] = ".gz"
URL_PATH_SEPARATOR: Final[str] = "/"
ROOT_BASE_TAG_BYTES: Final[bytes] = b'<base href="/">'
IPV6_VERSION: Final[int] = 6

mimetypes.add_type(MIME_JAVASCRIPT, ".js")
mimetypes.add_type(MIME_JAVASCRIPT, ".mjs")
mimetypes.add_type(MIME_WASM, ".wasm")
mimetypes.add_type(MIME_CSS, ".css")


def _parse_encoding_weights(
    accept_encoding: str | None,
) -> tuple[float | None, float | None, float | None]:
    """Parses RFC 9110 Accept-Encoding weights for (br, gzip, wildcard)."""
    if not accept_encoding:
        return None, None, None
    explicit_br_q: float | None = None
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
                if not math.isfinite(parsed) or not (0.0 <= parsed <= 1.0):
                    valid_q = False
                    break
                q_value = parsed
        if not valid_q:
            continue
        if coding == ENCODING_BROTLI:
            explicit_br_q = (
                q_value if explicit_br_q is None else max(explicit_br_q, q_value)
            )
        elif coding in (ENCODING_GZIP, ENCODING_X_GZIP):
            explicit_gzip_q = (
                q_value if explicit_gzip_q is None else max(explicit_gzip_q, q_value)
            )
        elif coding == ENCODING_WILDCARD:
            wildcard_q = q_value if wildcard_q is None else max(wildcard_q, q_value)
    return explicit_br_q, explicit_gzip_q, wildcard_q


def select_content_encoding(
    accept_encoding: str | None,
    *,
    has_brotli: bool,
    has_gzip: bool,
) -> str | None:
    """Selects 'br', 'gzip', or None per RFC 9110 quality weights (preferring br on ties)."""
    explicit_br_q, explicit_gzip_q, wildcard_q = _parse_encoding_weights(
        accept_encoding
    )
    fallback_q = wildcard_q if wildcard_q is not None else 0.0
    br_q = (
        (explicit_br_q if explicit_br_q is not None else fallback_q)
        if has_brotli
        else 0.0
    )
    gz_q = (
        (explicit_gzip_q if explicit_gzip_q is not None else fallback_q)
        if has_gzip
        else 0.0
    )
    if br_q > 0.0 and br_q >= gz_q:
        return ENCODING_BROTLI
    if gz_q > 0.0:
        return ENCODING_GZIP
    return None


def accepts_gzip_encoding(accept_encoding: str | None) -> bool:
    """Evaluates an RFC 9110 Accept-Encoding header for gzip support, honoring q=0."""
    return (
        select_content_encoding(accept_encoding, has_brotli=False, has_gzip=True)
        == ENCODING_GZIP
    )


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


def normalize_bind_host(raw_host: str) -> str:
    """Strips whitespace and optional IPv6 square brackets from a bind host."""
    trimmed = raw_host.strip()
    if trimmed.startswith("[") and trimmed.endswith("]"):
        return trimmed[1:-1]
    return trimmed


def parse_bind_ip(
    raw_host: str,
) -> ipaddress.IPv4Address | ipaddress.IPv6Address | None:
    """Parses `raw_host` as an IP literal when applicable, returning None for hostnames."""
    normalized = normalize_bind_host(raw_host)
    try:
        return ipaddress.ip_address(normalized)
    except ValueError:
        return None


def is_ipv6_bind_host(raw_host: str) -> bool:
    """Returns True when `raw_host` is an IPv6 address literal (e.g. `::` or `[::]`)."""
    parsed = parse_bind_ip(raw_host)
    return parsed is not None and parsed.version == IPV6_VERSION


def format_bind_url_host(raw_host: str) -> str:
    """Formats `raw_host` for HTTP URL display, bracketing IPv6 literals."""
    normalized = normalize_bind_host(raw_host)
    if is_ipv6_bind_host(normalized):
        return f"[{normalized}]"
    return normalized


def rewrite_subpath_index_base_href(
    payload: bytes, target: Path, web_root: Path
) -> bytes:
    """Scopes root `<base href="/">` on subdirectory `index.html` files to their served URL prefix."""
    resolved_root = web_root.resolve()
    resolved_target = target.resolve()
    if (
        resolved_target.name != INDEX_FILENAME
        or resolved_target.parent == resolved_root
    ):
        return payload
    if ROOT_BASE_TAG_BYTES not in payload:
        return payload
    rel_dir = resolved_target.parent.relative_to(resolved_root).as_posix()
    encoded_dir = urllib.parse.quote(rel_dir, safe=URL_PATH_SEPARATOR)
    scoped_tag = (
        f'<base href="{URL_PATH_SEPARATOR}{encoded_dir}{URL_PATH_SEPARATOR}">'.encode(
            "utf-8"
        )
    )
    return payload.replace(ROOT_BASE_TAG_BYTES, scoped_tag, 1)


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
                favicon_target = self.resolve_safe_target(FAVICON_ROUTE)
                if favicon_target is None or not favicon_target.is_file():
                    self.send_response(http.HTTPStatus.NO_CONTENT)
                    self.end_headers()
                    return None

            target = self.resolve_safe_target(self.path)
            if target is None:
                self.send_error(http.HTTPStatus.FORBIDDEN, "Forbidden path")
                return None

            if target.is_dir():
                index_file = (target / INDEX_FILENAME).resolve()
                if index_file.is_relative_to(resolved_root) and index_file.is_file():
                    if not clean_route.endswith(URL_PATH_SEPARATOR):
                        no_frag = self.path.split("#", 1)[0]
                        _, sep, query = no_frag.partition("?")
                        redirect_target = (
                            f"{clean_route}{URL_PATH_SEPARATOR}?{query}"
                            if sep
                            else f"{clean_route}{URL_PATH_SEPARATOR}"
                        )
                        self.send_response(http.HTTPStatus.MOVED_PERMANENTLY)
                        self.send_header(HEADER_LOCATION, redirect_target)
                        self.send_header(HEADER_CONTENT_LENGTH, "0")
                        self.end_headers()
                        return None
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

            is_subpath_index = (
                target.name == INDEX_FILENAME and target.parent != resolved_root
            )
            accept_enc = self.headers.get(HEADER_ACCEPT_ENCODING, "")
            target_mtime = target.stat().st_mtime
            br_candidate = Path(f"{target}{BROTLI_SUFFIX}")
            gz_candidate = Path(f"{target}{GZIP_SUFFIX}")
            has_br = (
                not is_subpath_index
                and not br_candidate.is_symlink()
                and br_candidate.is_file()
                and br_candidate.resolve().is_relative_to(resolved_root)
                and br_candidate.stat().st_mtime >= target_mtime
            )
            has_gz = (
                not is_subpath_index
                and not gz_candidate.is_symlink()
                and gz_candidate.is_file()
                and gz_candidate.resolve().is_relative_to(resolved_root)
                and gz_candidate.stat().st_mtime >= target_mtime
            )
            chosen_encoding = select_content_encoding(
                accept_enc, has_brotli=has_br, has_gzip=has_gz
            )
            if chosen_encoding == ENCODING_BROTLI:
                serve_path = br_candidate
            elif chosen_encoding == ENCODING_GZIP:
                serve_path = gz_candidate
            else:
                serve_path = target

            try:
                with open(serve_path, "rb") as fh:
                    stat_info = os.fstat(fh.fileno())
                    payload = fh.read()
            except OSError:
                self.send_error(http.HTTPStatus.NOT_FOUND, "File not found")
                return None

            if is_subpath_index:
                payload = rewrite_subpath_index_base_href(
                    payload, target, resolved_root
                )

            ctype = self.guess_type(str(target))
            self.send_response(http.HTTPStatus.OK)
            self.send_header(HEADER_CONTENT_TYPE, ctype)
            self.send_header(HEADER_VARY, HEADER_ACCEPT_ENCODING)
            if chosen_encoding is not None:
                self.send_header(HEADER_CONTENT_ENCODING, chosen_encoding)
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
            self.send_header(HEADER_CORP, CORP_SAME_ORIGIN)
            self.send_header(HEADER_NOSNIFF, NOSNIFF_VALUE)
            self.send_header(HEADER_CACHE_CONTROL, CACHE_CONTROL_NO_CACHE)
            self.send_header(HEADER_CONNECTION, CONNECTION_CLOSE)
            super().end_headers()

    return BoundedWasmHandler


class ReusableThreadingTcpServer(socketserver.ThreadingTCPServer):
    """Threaded TCP server with address reuse and bounded listen backlog."""

    allow_reuse_address = True
    daemon_threads = True
    request_queue_size = REQUEST_QUEUE_SIZE


class ReusableThreadingTcpServerV6(ReusableThreadingTcpServer):
    """Dual-stack IPv6 (accepting IPv4-mapped peers when bound to `::`) TCP server."""

    address_family = socket.AF_INET6

    def server_bind(self) -> None:
        host_addr = str(self.server_address[0])
        requested_port = int(self.server_address[1])
        bind_ip = parse_bind_ip(host_addr)
        if bind_ip is not None and bind_ip.is_unspecified:
            try:
                self.socket.setsockopt(socket.IPPROTO_IPV6, socket.IPV6_V6ONLY, 0)
            except OSError as err:
                print(
                    f"[serve_wasm] Warning: could not enable dual-stack IPv6/IPv4 socket: {err}",
                    file=sys.stderr,
                )
        try:
            super().server_bind()
        except OSError as err:
            if requested_port != 0 or err.errno != errno.EADDRINUSE:
                raise
            self._bind_non_ephemeral_fallback_port(host_addr, err)

    def _bind_non_ephemeral_fallback_port(
        self, host_addr: str, initial_err: OSError
    ) -> None:
        start_offset = (os.getpid() * PID_PORT_STRIDE) % NON_EPHEMERAL_PORT_SPAN
        last_err = initial_err
        for step in range(NON_EPHEMERAL_PORT_SPAN):
            candidate_port = (
                NON_EPHEMERAL_PORT_MIN + (start_offset + step) % NON_EPHEMERAL_PORT_SPAN
            )
            self.server_address = (host_addr, candidate_port)
            try:
                super().server_bind()
            except OSError as err:
                if err.errno != errno.EADDRINUSE:
                    raise
                last_err = err
            else:
                return
        raise last_err


def create_wasm_http_server(
    host: str,
    port: int,
    handler_cls: type[http.server.SimpleHTTPRequestHandler],
) -> ReusableThreadingTcpServer:
    """Creates an IPv4 or dual-stack IPv6 threaded HTTP server for `host:port`."""
    normalized_host = normalize_bind_host(host)
    server_cls = (
        ReusableThreadingTcpServerV6
        if is_ipv6_bind_host(normalized_host)
        else ReusableThreadingTcpServer
    )
    return server_cls((normalized_host, port), handler_cls)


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
    with create_wasm_http_server(args.host, args.port, handler_cls) as httpd:
        display_host = format_bind_url_host(args.host)
        print(f"Serving {web_root} at http://{display_host}:{args.port}")
        try:
            httpd.serve_forever()
        except KeyboardInterrupt:
            return 0
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
