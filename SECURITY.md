# Security Policy

## Supported Versions

Tona is currently in active `0.1.x` development. Security fixes are applied to the
latest `main` branch and the most recent `0.1.x` release.

| Version          | Supported |
| :--------------- | :-------- |
| `main` / `0.1.x` | Yes       |
| `< 0.1.0`        | No        |

## Reporting a Vulnerability

Please **do not** report security vulnerabilities through public GitHub issues or pull
requests.

Instead, open a private report via **GitHub Security Advisories**:
<https://github.com/domenukk/vibevy/security/advisories/new>

Include, where possible:

1. Affected crate, binary, or endpoint (for example `tona-server`, `tona-render`,
   `tonband`, `tonalang`, `tonband-plugin-host`, or WebAssembly bindings).
2. A minimal reproduction (`.tona` script, HTTP/WebSocket request, or audio/archive asset).
3. Impact assessment (crash/DoS, memory unsafety, sandbox escape, SSRF, path traversal,
   or authentication/authorization bypass).

We aim to acknowledge reports within 7 days and coordinate a fix and advisory before
public disclosure.

## Security Model

### `tona-server` (Local Studio & Collaboration Daemon)

- **Loopback by default:** `tona-server` binds to `127.0.0.1` unless explicitly configured
  for LAN/remote listening. Binding to a non-loopback address requires explicit bearer-token
  authentication.
- **Authentication & RBAC:** Authenticated endpoints verify bearer tokens in constant time
  and enforce role-based access control (`viewer`, `performer`, `producer`, `owner`) across
  HTTP REST and WebSocket collaboration sessions, alongside strict `Origin` validation to
  block cross-site request and WebSocket hijacking.
- **SSRF & path confinement:** Outbound remote sample/LLM proxy fetches validate target
  schemes and reject private/link-local metadata addresses unless explicitly configured by
  the operator. Workspace file, sample, and ZIP/bundle operations reject `..` traversal,
  absolute paths outside the project root, and decompression bombs.

### Compiler, Offline Renderer, & Audio Decoding

- **Bounded untrusted `.tona` parsing:** The Tona lexer, parser, and evaluator cap
  expression recursion depth, expansion counts, and allocation sizes, returning structured
  diagnostics instead of panicking on malformed input.
- **Audio & archive inputs:** Decoders and `.tona`/`.als` importers enforce size and frame
  bounds; real-time audio callbacks avoid unbounded allocations and panics. Default
  `tonalang` builds omit the native C LAME MP3 encoder (`mp3lame-sys`, `LGPL-3.0-or-later`)
  and HTTP server stack (`axum`/`hyper`/`tokio`) unless explicitly opted in via `--features mp3`
  or `--features server`.

### Third-Party Audio Plugin Hosting (`VST3` / `CLAP` / `AU`)

- **Process isolation:** Third-party native plugins (`tonband-plugin-host`,
  `tonband-clap-host`, `tonband-au-host`) run in dedicated out-of-process worker binaries
  communicating over bounded loopback/shared-memory IPC so plugin crashes do not bring down
  the studio audio engine.
- **Native code trust boundary:** Third-party VST3, CLAP, and Audio Unit binaries execute
  native machine code with the OS privileges of the host worker process. Only load plugins
  from trusted vendors; process isolation provides crash containment, not a kernel sandbox
  against malicious plugin binaries.
