//! Whole-repo `M37.2` artifact freshness, stripped `--release` WebAssembly
//! section hygiene, RFC 1952 GZIP integrity, and web/FFI byte-identity suite.

#![cfg(not(target_arch = "wasm32"))]

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::UNIX_EPOCH,
};

const WASM_MAGIC_AND_VERSION: [u8; 8] = [0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];
const WASM_CUSTOM_SECTION_ID: u8 = 0;
const WASM_TYPE_SECTION_ID: u8 = 1;
const WASM_DATA_SECTION_ID: u8 = 11;

const BANNED_WASM_PATH_SUBSTRINGS: [(&str, &[u8]); 3] = [
    ("/usr/local/", b"/usr/local/"),
    ("/home/", b"/home/"),
    ("/Users/", b"/Users/"),
];

const LEB128_U32_MAX_BYTES: usize = 5;
const LEB128_CONTINUATION_BIT: u8 = 0x80;
const LEB128_PAYLOAD_MASK: u8 = 0x7f;
const LEB128_SHIFT_STEP: u32 = 7;
const LEB128_FIFTH_BYTE_HIGH_BITS_MASK: u8 = 0xf0;

const MIN_RELEASE_WASM_BYTES: u64 = 1_000_000;
const MAX_TONARACK_BG_WASM_BYTES: u64 = 35_000_000;
const MAX_TONA_AUDIO_WASM_BYTES: u64 = 12_800_000;
const MAX_TONA_STUDIO_WASM_BYTES: u64 = 17_500_000;
const MAX_WEB_EMBED_AUDIO_WASM_BYTES: u64 = 12_800_000;

const GZIP_DEFLATE_HEADER_PREFIX: [u8; 3] = [0x1f, 0x8b, 0x08];
const MIN_GZIP_FRAME_BYTES: usize = 18;
const GZIP_ISIZE_TRAILER_BYTES: usize = 4;
const U32_LOW_MASK_U64: u64 = 0xffff_ffff;
const GZIP_BIN: &str = "gzip";
const GZIP_TEST_FLAG: &str = "-t";
const NODE_BIN: &str = "node";
const BROTLI_SUFFIX: &str = ".br";
const BROTLI_VERIFY_NODE_SCRIPT: &str = r#"
const fs = require("node:fs");
const zlib = require("node:zlib");
const raw = fs.readFileSync(process.argv[1]);
const br = fs.readFileSync(process.argv[2]);
const decoded = zlib.brotliDecompressSync(br);
if (!decoded.equals(raw)) {
  process.stderr.write(`decoded length ${decoded.length} != raw length ${raw.length} or bytes differ\n`);
  process.exit(1);
}
"#;

const NS_PER_SEC: u128 = 1_000_000_000;
const SYNTHETIC_OLDER_EPOCH_SECS: u64 = 1_760_000_051;
const SYNTHETIC_SOURCE_EPOCH_SECS: u64 = 1_760_000_103;
const SYNTHETIC_NEWER_EPOCH_SECS: u64 = 1_760_000_209;

const TONARACK_BG_WASM_REL: &str = "out/tonarack_bg.wasm";
const TONA_AUDIO_WASM_REL: &str = "tona/web/pkg/tonband_wasm_bg.wasm";
const TONA_STUDIO_WASM_REL: &str = "tona/web/pkg/tona_studio_wasm_bg.wasm";
const WEB_EMBED_AUDIO_WASM_REL: &str = "examples/web_embedding/pkg/tonband_wasm_bg.wasm";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct WasmBundleBudget {
    rel_path: &'static str,
    min_bytes: u64,
    max_bytes: u64,
}

const STRIPPED_RELEASE_WASM_BUDGETS: [WasmBundleBudget; 4] = [
    WasmBundleBudget {
        rel_path: TONARACK_BG_WASM_REL,
        min_bytes: MIN_RELEASE_WASM_BYTES,
        max_bytes: MAX_TONARACK_BG_WASM_BYTES,
    },
    WasmBundleBudget {
        rel_path: TONA_AUDIO_WASM_REL,
        min_bytes: MIN_RELEASE_WASM_BYTES,
        max_bytes: MAX_TONA_AUDIO_WASM_BYTES,
    },
    WasmBundleBudget {
        rel_path: TONA_STUDIO_WASM_REL,
        min_bytes: MIN_RELEASE_WASM_BYTES,
        max_bytes: MAX_TONA_STUDIO_WASM_BYTES,
    },
    WasmBundleBudget {
        rel_path: WEB_EMBED_AUDIO_WASM_REL,
        min_bytes: MIN_RELEASE_WASM_BYTES,
        max_bytes: MAX_WEB_EMBED_AUDIO_WASM_BYTES,
    },
];

const GZIP_ARTIFACT_PAIRS: [(&str, &str); 9] = [
    ("out/tonarack_bg.wasm", "out/tonarack_bg.wasm.gz"),
    ("out/tonarack.js", "out/tonarack.js.gz"),
    (
        "tona/web/pkg/tonband_wasm_bg.wasm",
        "tona/web/pkg/tonband_wasm_bg.wasm.gz",
    ),
    (
        "tona/web/pkg/tonband_wasm.js",
        "tona/web/pkg/tonband_wasm.js.gz",
    ),
    (
        "tona/web/pkg/tona_studio_wasm_bg.wasm",
        "tona/web/pkg/tona_studio_wasm_bg.wasm.gz",
    ),
    (
        "tona/web/pkg/tona_studio_wasm.js",
        "tona/web/pkg/tona_studio_wasm.js.gz",
    ),
    (
        "examples/web_embedding/pkg/tonband_wasm_bg.wasm",
        "examples/web_embedding/pkg/tonband_wasm_bg.wasm.gz",
    ),
    (
        "examples/web_embedding/pkg/tonband_wasm.js",
        "examples/web_embedding/pkg/tonband_wasm.js.gz",
    ),
    (
        "examples/web_embedding/pkg/worklet.mjs",
        "examples/web_embedding/pkg/worklet.mjs.gz",
    ),
];

const TONA_WEB_DIR_REL: &str = "tona/web";
const TONA_BUILD_WEB_DIR_REL: &str = "tona/build/web";
const LINUX_RELEASE_BUNDLE_DIR_REL: &str = "tona/build/linux/x64/release/bundle";
const LINUX_RELEASE_BUNDLE_EXE_REL: &str = "tona/build/linux/x64/release/bundle/tona";
const LINUX_RELEASE_BUNDLE_LIBAPP_REL: &str = "tona/build/linux/x64/release/bundle/lib/libapp.so";
const LINUX_RELEASE_BUNDLE_LIBTONALANG_REL: &str =
    "tona/build/linux/x64/release/bundle/lib/libtonalang.so";
const LINUX_RELEASE_BUNDLE_LIBSTUDIO_REL: &str =
    "tona/build/linux/x64/release/bundle/lib/libtona_studio_native.so";
#[cfg(unix)]
const POSIX_ANY_EXEC_BITS: u32 = 0o111;
#[cfg(unix)]
const POSIX_MODE_MASK: u32 = 0o777;

const TONA_SYNCED_WEB_FILES: [&str; 27] = [
    "live_session_bridge.js",
    "sw.js",
    "telemetry_decoder.js",
    "tonband.js",
    "tona_rust_worklet.js",
    "tona_studio_worker.js",
    "vocal_models.js",
    "wasm_plugin_host.js",
    "web_video_muxer.js",
    "pkg/.gitignore",
    "pkg/package.json",
    "pkg/tonband_wasm.d.ts",
    "pkg/tonband_wasm.js",
    "pkg/tonband_wasm.js.br",
    "pkg/tonband_wasm.js.gz",
    "pkg/tonband_wasm_bg.wasm",
    "pkg/tonband_wasm_bg.wasm.br",
    "pkg/tonband_wasm_bg.wasm.d.ts",
    "pkg/tonband_wasm_bg.wasm.gz",
    "pkg/tona_studio_wasm.d.ts",
    "pkg/tona_studio_wasm.js",
    "pkg/tona_studio_wasm.js.br",
    "pkg/tona_studio_wasm.js.gz",
    "pkg/tona_studio_wasm_bg.wasm",
    "pkg/tona_studio_wasm_bg.wasm.br",
    "pkg/tona_studio_wasm_bg.wasm.d.ts",
    "pkg/tona_studio_wasm_bg.wasm.gz",
];

fn debug_libtonalang_rel() -> String {
    let pfx = std::env::consts::DLL_PREFIX;
    let sfx = std::env::consts::DLL_SUFFIX;
    format!("target/debug/{pfx}tonalang{sfx}")
}

fn server_tmp_ffi_dylib_path() -> PathBuf {
    let pfx = std::env::consts::DLL_PREFIX;
    let sfx = std::env::consts::DLL_SUFFIX;
    std::env::temp_dir().join(format!("{pfx}tonalang_server{sfx}"))
}

fn native_repo_artifacts_rel() -> [String; 8] {
    let pfx = std::env::consts::DLL_PREFIX;
    let sfx = std::env::consts::DLL_SUFFIX;
    let exe = std::env::consts::EXE_SUFFIX;
    [
        format!("target/release/tona-render{exe}"),
        format!("target/release/tona-fmt{exe}"),
        format!("target/release/tona-server{exe}"),
        format!("target/release/{pfx}tonalang{sfx}"),
        format!("target/release/{pfx}tona_studio_native{sfx}"),
        format!("target/debug/{pfx}tonalang{sfx}"),
        format!("target/debug/{pfx}tona_studio_native{sfx}"),
        format!("target/debug/tona-server{exe}"),
    ]
}

const SOURCE_WALK_DIRS_REL: [&str; 5] = ["crates", "src/worker", "src/sdk", "tona/lib", "examples"];

const SOURCE_SINGLE_FILES_REL: [&str; 6] = [
    "tona/web/index.html",
    "tona/pubspec.yaml",
    "Justfile",
    "package.json",
    "scripts/build_wasm.ts",
    "scripts/finalize_tonband_wasm_pkg.mjs",
];

const SKIPPED_SOURCE_DIR_NAMES: [&str; 6] = [
    "target",
    "node_modules",
    "pkg",
    ".dart_tool",
    "build",
    ".git",
];

const TRACKED_SOURCE_EXTENSIONS: [&str; 9] = [
    "rs", "tona", "ts", "mjs", "dart", "wgsl", "toml", "yaml", "html",
];

const COMPILED_DECLARATION_SUFFIX: &str = ".d.ts";
const COMPILED_JS_SUFFIX: &str = ".js";

const REQUIRED_FRESH_WEB_AND_SDK_ARTIFACTS_REL: [&str; 80] = [
    // Bevy modular synth release WASM + JS + GZIP + Brotli + TS declarations (8)
    "out/tonarack_bg.wasm",
    "out/tonarack_bg.wasm.br",
    "out/tonarack_bg.wasm.gz",
    "out/tonarack.js",
    "out/tonarack.js.br",
    "out/tonarack.js.gz",
    "out/tonarack.d.ts",
    "out/tonarack_bg.wasm.d.ts",
    // Flutter web WASM & JS entrypoint bundles (2)
    "tona/build/web/main.dart.wasm",
    "tona/build/web/main.dart.js",
    // Studio web worker JS (9) + WASM pkg + GZIP + Brotli (16) in tona/web/ (25)
    "tona/web/live_session_bridge.js",
    "tona/web/sw.js",
    "tona/web/telemetry_decoder.js",
    "tona/web/tonband.js",
    "tona/web/tona_rust_worklet.js",
    "tona/web/tona_studio_worker.js",
    "tona/web/vocal_models.js",
    "tona/web/wasm_plugin_host.js",
    "tona/web/web_video_muxer.js",
    "tona/web/pkg/tonband_wasm.d.ts",
    "tona/web/pkg/tonband_wasm.js",
    "tona/web/pkg/tonband_wasm.js.br",
    "tona/web/pkg/tonband_wasm.js.gz",
    "tona/web/pkg/tonband_wasm_bg.wasm",
    "tona/web/pkg/tonband_wasm_bg.wasm.br",
    "tona/web/pkg/tonband_wasm_bg.wasm.d.ts",
    "tona/web/pkg/tonband_wasm_bg.wasm.gz",
    "tona/web/pkg/tona_studio_wasm.d.ts",
    "tona/web/pkg/tona_studio_wasm.js",
    "tona/web/pkg/tona_studio_wasm.js.br",
    "tona/web/pkg/tona_studio_wasm.js.gz",
    "tona/web/pkg/tona_studio_wasm_bg.wasm",
    "tona/web/pkg/tona_studio_wasm_bg.wasm.br",
    "tona/web/pkg/tona_studio_wasm_bg.wasm.d.ts",
    "tona/web/pkg/tona_studio_wasm_bg.wasm.gz",
    // Synced counterparts in tona/build/web/ (25)
    "tona/build/web/live_session_bridge.js",
    "tona/build/web/sw.js",
    "tona/build/web/telemetry_decoder.js",
    "tona/build/web/tonband.js",
    "tona/build/web/tona_rust_worklet.js",
    "tona/build/web/tona_studio_worker.js",
    "tona/build/web/vocal_models.js",
    "tona/build/web/wasm_plugin_host.js",
    "tona/build/web/web_video_muxer.js",
    "tona/build/web/pkg/tonband_wasm.d.ts",
    "tona/build/web/pkg/tonband_wasm.js",
    "tona/build/web/pkg/tonband_wasm.js.br",
    "tona/build/web/pkg/tonband_wasm.js.gz",
    "tona/build/web/pkg/tonband_wasm_bg.wasm",
    "tona/build/web/pkg/tonband_wasm_bg.wasm.br",
    "tona/build/web/pkg/tonband_wasm_bg.wasm.d.ts",
    "tona/build/web/pkg/tonband_wasm_bg.wasm.gz",
    "tona/build/web/pkg/tona_studio_wasm.d.ts",
    "tona/build/web/pkg/tona_studio_wasm.js",
    "tona/build/web/pkg/tona_studio_wasm.js.br",
    "tona/build/web/pkg/tona_studio_wasm.js.gz",
    "tona/build/web/pkg/tona_studio_wasm_bg.wasm",
    "tona/build/web/pkg/tona_studio_wasm_bg.wasm.br",
    "tona/build/web/pkg/tona_studio_wasm_bg.wasm.d.ts",
    "tona/build/web/pkg/tona_studio_wasm_bg.wasm.gz",
    // Dual Node + Browser `tonband` WASM SDK pkg + GZIP + Brotli + compiled TS examples (15 + 5 = 20)
    "examples/web_embedding/pkg/package.json",
    "examples/web_embedding/pkg/tonband_wasm.d.ts",
    "examples/web_embedding/pkg/tonband_wasm.js",
    "examples/web_embedding/pkg/tonband_wasm.js.br",
    "examples/web_embedding/pkg/tonband_wasm.js.gz",
    "examples/web_embedding/pkg/tonband_wasm.node.d.mts",
    "examples/web_embedding/pkg/tonband_wasm.node.mjs",
    "examples/web_embedding/pkg/tonband_wasm_bg.wasm",
    "examples/web_embedding/pkg/tonband_wasm_bg.wasm.br",
    "examples/web_embedding/pkg/tonband_wasm_bg.wasm.d.ts",
    "examples/web_embedding/pkg/tonband_wasm_bg.wasm.gz",
    "examples/web_embedding/pkg/worklet.d.mts",
    "examples/web_embedding/pkg/worklet.mjs",
    "examples/web_embedding/pkg/worklet.mjs.br",
    "examples/web_embedding/pkg/worklet.mjs.gz",
    "examples/web_embedding/shared/worklet_polyfills.js",
    "examples/web_embedding/audio_engine_worklet/app.js",
    "examples/web_embedding/audio_engine_worklet/worklet_processor.js",
    "examples/web_embedding/tona_live_embed/app.js",
    "examples/web_embedding/tona_live_embed/worklet_processor.js",
];

#[derive(Debug, Clone, PartialEq, Eq)]
struct WasmSectionSummary {
    section_id: u8,
    payload_len: u32,
    custom_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MtimeRecord {
    label: String,
    mtime_ns: u128,
}

fn workspace_root() -> PathBuf {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("crates/tona-studio-native must live two levels below workspace root")
        .to_path_buf()
}

fn file_mtime_ns(path: &Path) -> Result<u128, String> {
    let meta =
        fs::metadata(path).map_err(|err| format!("failed to stat `{}`: {err}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("expected regular file at `{}`", path.display()));
    }
    let modified = meta
        .modified()
        .map_err(|err| format!("failed to read mtime for `{}`: {err}", path.display()))?;
    let elapsed = modified
        .duration_since(UNIX_EPOCH)
        .map_err(|err| format!("mtime precedes UNIX_EPOCH for `{}`: {err}", path.display()))?;
    Ok(u128::from(elapsed.as_secs()) * NS_PER_SEC + u128::from(elapsed.subsec_nanos()))
}

fn decode_uleb128_u32(bytes: &[u8], cursor: &mut usize) -> Result<u32, String> {
    let mut result = 0_u32;
    let mut shift = 0_u32;
    for byte_idx in 0..LEB128_U32_MAX_BYTES {
        let Some(&byte) = bytes.get(*cursor) else {
            return Err(format!(
                "unexpected EOF decoding uleb128 at byte offset {}",
                *cursor
            ));
        };
        *cursor += 1;
        if byte_idx + 1 == LEB128_U32_MAX_BYTES && (byte & LEB128_FIFTH_BYTE_HIGH_BITS_MASK) != 0 {
            return Err(format!(
                "overflow in 5th uleb128 byte 0x{byte:02x} at offset {}",
                *cursor - 1
            ));
        }
        result |= u32::from(byte & LEB128_PAYLOAD_MASK) << shift;
        if (byte & LEB128_CONTINUATION_BIT) == 0 {
            return Ok(result);
        }
        shift += LEB128_SHIFT_STEP;
    }
    Err(format!(
        "unterminated uleb128 sequence ending at offset {}",
        *cursor
    ))
}

fn parse_wasm_sections(bytes: &[u8]) -> Result<Vec<WasmSectionSummary>, String> {
    if bytes.len() < WASM_MAGIC_AND_VERSION.len() {
        return Err(format!(
            "WASM binary too short ({} bytes < {} header bytes)",
            bytes.len(),
            WASM_MAGIC_AND_VERSION.len()
        ));
    }
    if bytes[..WASM_MAGIC_AND_VERSION.len()] != WASM_MAGIC_AND_VERSION {
        return Err(format!(
            "invalid WASM magic/version header: {:02x?}",
            &bytes[..WASM_MAGIC_AND_VERSION.len()]
        ));
    }

    let mut cursor = WASM_MAGIC_AND_VERSION.len();
    let mut sections = Vec::new();
    while cursor < bytes.len() {
        let section_id = bytes[cursor];
        cursor += 1;
        let payload_len = decode_uleb128_u32(bytes, &mut cursor)?;
        let payload_len_usize = usize::try_from(payload_len).map_err(|err| {
            format!("section payload length {payload_len} overflowed usize: {err}")
        })?;
        let payload_end = cursor.checked_add(payload_len_usize).ok_or_else(|| {
            format!("section payload end overflow at offset {cursor} + {payload_len_usize}")
        })?;
        if payload_end > bytes.len() {
            return Err(format!(
                "section id {section_id} truncated: payload_end={payload_end} > file_len={}",
                bytes.len()
            ));
        }

        let custom_name = if section_id == WASM_CUSTOM_SECTION_ID {
            let mut custom_cursor = cursor;
            let name_len = decode_uleb128_u32(&bytes[..payload_end], &mut custom_cursor)?;
            let name_len_usize = usize::try_from(name_len)
                .map_err(|err| format!("custom section name length overflow: {err}"))?;
            let name_end = custom_cursor.checked_add(name_len_usize).ok_or_else(|| {
                format!("custom section name end overflow at offset {custom_cursor}")
            })?;
            if name_end > payload_end {
                return Err(format!(
                    "custom section name exceeds section bounds ({name_end} > {payload_end})"
                ));
            }
            let parsed_name = std::str::from_utf8(&bytes[custom_cursor..name_end])
                .map_err(|err| format!("invalid UTF-8 in custom section name: {err}"))?
                .to_owned();
            Some(parsed_name)
        } else {
            None
        };

        sections.push(WasmSectionSummary {
            section_id,
            payload_len,
            custom_name,
        });
        cursor = payload_end;
    }

    Ok(sections)
}

fn find_windows_users_path(bytes: &[u8]) -> Option<(usize, String)> {
    const PREFIX_LEN: usize = 9; // `<drive>:<sep>Users<sep>`
    bytes.windows(PREFIX_LEN).enumerate().find_map(|(off, w)| {
        let is_sep = |b: u8| b == b'/' || b == b'\\';
        if w[0].is_ascii_alphabetic()
            && w[1] == b':'
            && is_sep(w[2])
            && w[3..8].eq_ignore_ascii_case(b"users")
            && is_sep(w[8])
        {
            Some((off, String::from_utf8_lossy(w).into_owned()))
        } else {
            None
        }
    })
}

fn verify_wasm_no_workstation_paths(path: &Path, bytes: &[u8]) -> Result<(), String> {
    for (label, needle) in BANNED_WASM_PATH_SUBSTRINGS {
        if let Some(first_offset) = bytes.windows(needle.len()).position(|w| w == needle) {
            let count = bytes.windows(needle.len()).filter(|w| *w == needle).count();
            return Err(format!(
                "`{}` leaked unremapped workstation path `{label}` ({count} hit(s), first at byte offset {first_offset})",
                path.display()
            ));
        }
    }
    if let Some((first_offset, matched)) = find_windows_users_path(bytes) {
        return Err(format!(
            "`{}` leaked unremapped workstation path `{matched}` (first at byte offset {first_offset})",
            path.display()
        ));
    }
    Ok(())
}

fn verify_stripped_wasm_file(path: &Path) -> Result<(u64, Vec<WasmSectionSummary>), String> {
    let bytes =
        fs::read(path).map_err(|err| format!("failed to read `{}`: {err}", path.display()))?;
    let byte_len = u64::try_from(bytes.len())
        .map_err(|err| format!("file length overflow for `{}`: {err}", path.display()))?;
    let sections =
        parse_wasm_sections(&bytes).map_err(|err| format!("`{}`: {err}", path.display()))?;
    if sections.is_empty() {
        return Err(format!(
            "`{}` contains zero WebAssembly sections",
            path.display()
        ));
    }

    let custom_sections: Vec<String> = sections
        .iter()
        .filter(|sec| sec.section_id == WASM_CUSTOM_SECTION_ID)
        .map(|sec| {
            let label = sec.custom_name.as_deref().unwrap_or("<unnamed>");
            format!("{label:?} ({} bytes)", sec.payload_len)
        })
        .collect();

    if !custom_sections.is_empty() {
        return Err(format!(
            "`{}` ({} bytes) is NOT stripped — found {} custom section(s): {}",
            path.display(),
            byte_len,
            custom_sections.len(),
            custom_sections.join(", ")
        ));
    }

    verify_wasm_no_workstation_paths(path, &bytes)?;

    Ok((byte_len, sections))
}

fn verify_wasm_bundle_size_budget(
    budget: WasmBundleBudget,
    byte_len: u64,
    section_count: usize,
) -> Result<(), String> {
    if byte_len <= budget.min_bytes || byte_len > budget.max_bytes {
        return Err(format!(
            "`{}` violated WASM size budget ({} < size <= {}), got {byte_len} bytes across {section_count} standard sections",
            budget.rel_path, budget.min_bytes, budget.max_bytes
        ));
    }
    Ok(())
}

fn verify_gzip_pair(raw_path: &Path, gz_path: &Path) -> Result<(), String> {
    let raw_meta = fs::metadata(raw_path)
        .map_err(|err| format!("failed to stat raw file `{}`: {err}", raw_path.display()))?;
    let gz_bytes = fs::read(gz_path)
        .map_err(|err| format!("failed to read gzip file `{}`: {err}", gz_path.display()))?;

    if gz_bytes.len() < MIN_GZIP_FRAME_BYTES {
        return Err(format!(
            "`{}` is shorter than RFC 1952 minimum frame ({} < {MIN_GZIP_FRAME_BYTES})",
            gz_path.display(),
            gz_bytes.len()
        ));
    }
    if gz_bytes[..GZIP_DEFLATE_HEADER_PREFIX.len()] != GZIP_DEFLATE_HEADER_PREFIX {
        return Err(format!(
            "`{}` missing RFC 1952 GZIP deflate magic header: {:02x?}",
            gz_path.display(),
            &gz_bytes[..GZIP_DEFLATE_HEADER_PREFIX.len()]
        ));
    }

    let trailer_start = gz_bytes.len() - GZIP_ISIZE_TRAILER_BYTES;
    let trailer_bytes: [u8; GZIP_ISIZE_TRAILER_BYTES] = gz_bytes[trailer_start..]
        .try_into()
        .map_err(|err| format!("failed to slice 4-byte ISIZE trailer: {err}"))?;
    let actual_isize = u32::from_le_bytes(trailer_bytes);
    let expected_isize = u32::try_from(raw_meta.len() & U32_LOW_MASK_U64)
        .map_err(|err| format!("masked u32 conversion failed: {err}"))?;
    if actual_isize != expected_isize {
        return Err(format!(
            "`{}` RFC 1952 ISIZE trailer mismatch: gz trailer={actual_isize} vs `{}` raw_len_mod_2^32={expected_isize}",
            gz_path.display(),
            raw_path.display()
        ));
    }

    let raw_mtime_ns = file_mtime_ns(raw_path)?;
    let gz_mtime_ns = file_mtime_ns(gz_path)?;
    if gz_mtime_ns < raw_mtime_ns {
        return Err(format!(
            "`{}` is older than raw `{}` (gz_mtime_ns={gz_mtime_ns} < raw_mtime_ns={raw_mtime_ns})",
            gz_path.display(),
            raw_path.display()
        ));
    }

    let output = Command::new(GZIP_BIN)
        .arg(GZIP_TEST_FLAG)
        .arg(gz_path)
        .output()
        .map_err(|err| format!("failed to spawn `{GZIP_BIN} {GZIP_TEST_FLAG}`: {err}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "`{GZIP_BIN} {GZIP_TEST_FLAG} {}` failed with status {}: {}",
            gz_path.display(),
            output.status,
            stderr.trim()
        ));
    }

    Ok(())
}

fn verify_brotli_pair(raw_path: &Path, br_path: &Path) -> Result<(), String> {
    let br_meta = fs::metadata(br_path)
        .map_err(|err| format!("failed to stat brotli file `{}`: {err}", br_path.display()))?;
    if br_meta.len() == 0 {
        return Err(format!("`{}` must not be empty", br_path.display()));
    }
    let raw_mtime_ns = file_mtime_ns(raw_path)?;
    let br_mtime_ns = file_mtime_ns(br_path)?;
    if br_mtime_ns < raw_mtime_ns {
        return Err(format!(
            "`{}` is older than raw `{}` (br_mtime_ns={br_mtime_ns} < raw_mtime_ns={raw_mtime_ns})",
            br_path.display(),
            raw_path.display()
        ));
    }
    let output = Command::new(NODE_BIN)
        .arg("-e")
        .arg(BROTLI_VERIFY_NODE_SCRIPT)
        .arg(raw_path)
        .arg(br_path)
        .output()
        .map_err(|err| format!("failed to spawn `{NODE_BIN}` for brotli verification: {err}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "brotli round-trip verification failed for `{}` (status {}): {}",
            br_path.display(),
            output.status,
            stderr.trim()
        ));
    }
    Ok(())
}

fn verify_non_empty_byte_identical(left: &Path, right: &Path) -> Result<usize, String> {
    let left_bytes =
        fs::read(left).map_err(|err| format!("failed to read `{}`: {err}", left.display()))?;
    let right_bytes =
        fs::read(right).map_err(|err| format!("failed to read `{}`: {err}", right.display()))?;

    if left_bytes.is_empty() {
        return Err(format!("`{}` must not be empty", left.display()));
    }
    if right_bytes.is_empty() {
        return Err(format!("`{}` must not be empty", right.display()));
    }
    if left_bytes != right_bytes {
        let first_diff = left_bytes
            .iter()
            .zip(right_bytes.iter())
            .position(|(a, b)| a != b)
            .unwrap_or_else(|| left_bytes.len().min(right_bytes.len()));
        return Err(format!(
            "byte drift between `{}` ({} bytes) and `{}` ({} bytes) at byte offset {first_diff}",
            left.display(),
            left_bytes.len(),
            right.display(),
            right_bytes.len()
        ));
    }

    Ok(left_bytes.len())
}

const BANNED_BUILD_WEB_ROOT_EXTENSIONS: [&str; 6] = ["mp3", "wav", "flac", "ogg", "log", "tmp"];
const BANNED_BUILD_WEB_ROOT_NAMES: [&str; 2] = ["out", "modular_synth.html"];
const FLUTTER_BOOTSTRAP_JS_NAME: &str = "flutter_bootstrap.js";
const LOCAL_CANVASKIT_CONFIG_TOKEN: &str = "\"useLocalCanvasKit\":true";

fn verify_flutter_bootstrap_uses_local_canvaskit(bootstrap_path: &Path) -> Result<(), String> {
    let text = fs::read_to_string(bootstrap_path).map_err(|err| {
        format!(
            "failed reading `{}` for local CanvasKit verification: {err}",
            bootstrap_path.display()
        )
    })?;
    if !text.contains(LOCAL_CANVASKIT_CONFIG_TOKEN) {
        return Err(format!(
            "`{FLUTTER_BOOTSTRAP_JS_NAME}` is missing `{LOCAL_CANVASKIT_CONFIG_TOKEN}` \
             (rebuild with `flutter build web --wasm --no-web-resources-cdn`)"
        ));
    }
    Ok(())
}

fn collect_build_web_symlinks_recursive(
    root_dir: &Path,
    cur_dir: &Path,
    violations: &mut Vec<String>,
) -> Result<(), String> {
    let entries = fs::read_dir(cur_dir)
        .map_err(|err| format!("failed to read `{}`: {err}", cur_dir.display()))?;
    for entry_res in entries {
        let entry = entry_res
            .map_err(|err| format!("failed reading entry in `{}`: {err}", cur_dir.display()))?;
        let path = entry.path();
        let ft = entry
            .file_type()
            .map_err(|err| format!("failed reading file_type for `{}`: {err}", path.display()))?;
        if ft.is_symlink() {
            let rel = match path.strip_prefix(root_dir) {
                Ok(p) => p.display().to_string(),
                Err(_prefix_err) => path.display().to_string(),
            };
            violations.push(format!("stray symlink `{rel}`"));
        } else if ft.is_dir() {
            collect_build_web_symlinks_recursive(root_dir, &path, violations)?;
        }
    }
    Ok(())
}

fn verify_clean_build_web_root(build_web_dir: &Path) -> Result<(), String> {
    let entries = fs::read_dir(build_web_dir).map_err(|err| {
        format!(
            "failed to read build/web directory `{}`: {err}",
            build_web_dir.display()
        )
    })?;
    let mut violations = Vec::new();
    for entry_res in entries {
        let entry = entry_res.map_err(|err| {
            format!(
                "failed reading entry in `{}`: {err}",
                build_web_dir.display()
            )
        })?;
        let path = entry.path();
        let file_name = entry.file_name().to_string_lossy().into_owned();
        let file_type = entry
            .file_type()
            .map_err(|err| format!("failed reading file_type for `{}`: {err}", path.display()))?;
        if file_type.is_symlink() {
            violations.push(format!("stray symlink `{file_name}`"));
            continue;
        }
        if BANNED_BUILD_WEB_ROOT_NAMES
            .iter()
            .any(|banned| file_name.eq_ignore_ascii_case(banned))
        {
            violations.push(format!("stray root entry `{file_name}`"));
            continue;
        }
        if file_type.is_file()
            && file_name == FLUTTER_BOOTSTRAP_JS_NAME
            && let Err(bootstrap_err) = verify_flutter_bootstrap_uses_local_canvaskit(&path)
        {
            violations.push(bootstrap_err);
            continue;
        }
        if file_type.is_dir() {
            collect_build_web_symlinks_recursive(build_web_dir, &path, &mut violations)?;
            continue;
        }
        if let Some(ext) = path.extension().and_then(|e| e.to_str())
            && BANNED_BUILD_WEB_ROOT_EXTENSIONS
                .iter()
                .any(|banned| ext.eq_ignore_ascii_case(banned))
        {
            violations.push(format!("stray `.{ext}` artifact `{file_name}`"));
        }
    }
    violations.sort();
    if !violations.is_empty() {
        return Err(format!(
            "`{}` contains {} non-release artifact(s): {}",
            build_web_dir.display(),
            violations.len(),
            violations.join(", ")
        ));
    }
    Ok(())
}

fn is_tracked_source_file(path: &Path) -> bool {
    let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    if file_name.ends_with(COMPILED_DECLARATION_SUFFIX) || file_name.ends_with(COMPILED_JS_SUFFIX) {
        return false;
    }
    let Some(ext) = path.extension().and_then(|ext| ext.to_str()) else {
        return false;
    };
    TRACKED_SOURCE_EXTENSIONS.contains(&ext)
}

fn walk_source_dir_recursive(
    base_root: &Path,
    dir: &Path,
    records: &mut Vec<MtimeRecord>,
) -> Result<(), String> {
    let entries = fs::read_dir(dir)
        .map_err(|err| format!("failed to read source dir `{}`: {err}", dir.display()))?;
    for entry_res in entries {
        let entry = entry_res
            .map_err(|err| format!("failed reading entry in `{}`: {err}", dir.display()))?;
        let path = entry.path();
        let file_type = entry
            .file_type()
            .map_err(|err| format!("failed reading file_type for `{}`: {err}", path.display()))?;
        if file_type.is_dir() {
            let skip = path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|name| SKIPPED_SOURCE_DIR_NAMES.contains(&name));
            if !skip {
                walk_source_dir_recursive(base_root, &path, records)?;
            }
        } else if file_type.is_file() && is_tracked_source_file(&path) {
            let rel_label = path
                .strip_prefix(base_root)
                .map_err(|err| format!("strip_prefix failed for `{}`: {err}", path.display()))?
                .to_string_lossy()
                .replace('\\', "/");
            let mtime_ns = file_mtime_ns(&path)?;
            records.push(MtimeRecord {
                label: rel_label,
                mtime_ns,
            });
        }
    }
    Ok(())
}

fn collect_newest_source(
    base_root: &Path,
    walk_dirs_rel: &[&str],
    single_files_rel: &[&str],
) -> Result<MtimeRecord, String> {
    let mut records = Vec::new();
    for rel_dir in walk_dirs_rel {
        let dir_path = base_root.join(rel_dir);
        walk_source_dir_recursive(base_root, &dir_path, &mut records)?;
    }
    for rel_file in single_files_rel {
        let file_path = base_root.join(rel_file);
        let mtime_ns = file_mtime_ns(&file_path)?;
        records.push(MtimeRecord {
            label: (*rel_file).to_owned(),
            mtime_ns,
        });
    }
    records
        .into_iter()
        .max_by_key(|rec| rec.mtime_ns)
        .ok_or_else(|| {
            format!(
                "zero tracked source files discovered under `{}`",
                base_root.display()
            )
        })
}

fn verify_artifacts_strictly_newer_than_source(
    newest_source: &MtimeRecord,
    artifact_paths: &[(String, PathBuf)],
) -> Result<MtimeRecord, String> {
    let mut missing_or_invalid = Vec::new();
    let mut stale_artifacts = Vec::new();
    let mut oldest_artifact: Option<MtimeRecord> = None;

    for (label, path) in artifact_paths {
        match fs::metadata(path) {
            Ok(meta) => {
                if !meta.is_file() || meta.len() == 0 {
                    missing_or_invalid.push(format!(
                        "`{label}` (`{}` is empty or not a regular file)",
                        path.display()
                    ));
                    continue;
                }
            }
            Err(err) => {
                missing_or_invalid.push(format!("`{label}` (`{}`: {err})", path.display()));
                continue;
            }
        }

        let mtime_ns = file_mtime_ns(path)?;
        if mtime_ns <= newest_source.mtime_ns {
            stale_artifacts.push(format!("{label} (mtime_ns={mtime_ns})"));
        }
        let candidate = MtimeRecord {
            label: label.clone(),
            mtime_ns,
        };
        let replace_oldest = match &oldest_artifact {
            Some(current_oldest) => candidate.mtime_ns < current_oldest.mtime_ns,
            None => true,
        };
        if replace_oldest {
            oldest_artifact = Some(candidate);
        }
    }

    if !missing_or_invalid.is_empty() {
        return Err(format!(
            "missing or empty required build artifact(s) ({}): {}",
            missing_or_invalid.len(),
            missing_or_invalid.join(", ")
        ));
    }

    let oldest = oldest_artifact.ok_or_else(|| "no artifacts provided to verify".to_owned())?;
    if !stale_artifacts.is_empty() || oldest.mtime_ns <= newest_source.mtime_ns {
        return Err(format!(
            "stale build artifact(s): oldest_artifact=`{}` (min_artifact_mtime_ns={}) <= newest_source=`{}` (max_source_mtime_ns={}); stale list ({}): {}",
            oldest.label,
            oldest.mtime_ns,
            newest_source.label,
            newest_source.mtime_ns,
            stale_artifacts.len(),
            stale_artifacts.join(", ")
        ));
    }

    Ok(oldest)
}

#[cfg(unix)]
fn verify_posix_executable_artifacts(artifact_paths: &[(String, PathBuf)]) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;

    let mut non_exec = Vec::new();
    for (label, path) in artifact_paths {
        let meta = fs::metadata(path)
            .map_err(|err| format!("failed to stat `{label}` (`{}`): {err}", path.display()))?;
        let mode = meta.permissions().mode() & POSIX_MODE_MASK;
        if (mode & POSIX_ANY_EXEC_BITS) == 0 {
            non_exec.push(format!("{label} (mode=0o{mode:03o})"));
        }
    }
    if !non_exec.is_empty() {
        return Err(format!(
            "non-executable native artifact(s) ({}): {}; fix with `chmod 755 <path>`",
            non_exec.len(),
            non_exec.join(", ")
        ));
    }
    Ok(())
}

#[cfg(not(unix))]
fn verify_posix_executable_artifacts(artifact_paths: &[(String, PathBuf)]) -> Result<(), String> {
    for (label, path) in artifact_paths {
        let meta = fs::metadata(path)
            .map_err(|err| format!("failed to stat `{label}` (`{}`): {err}", path.display()))?;
        if !meta.is_file() {
            return Err(format!(
                "expected regular file for `{label}` (`{}`)",
                path.display()
            ));
        }
    }
    Ok(())
}

fn verify_linux_release_bundle_parity_and_freshness(
    base_root: &Path,
    newest_source: &MtimeRecord,
) -> Result<(), String> {
    let bundle_dir = base_root.join(LINUX_RELEASE_BUNDLE_DIR_REL);
    if !bundle_dir.exists() {
        return Ok(());
    }
    let bundle_artifacts = [
        (
            LINUX_RELEASE_BUNDLE_EXE_REL.to_owned(),
            base_root.join(LINUX_RELEASE_BUNDLE_EXE_REL),
        ),
        (
            LINUX_RELEASE_BUNDLE_LIBAPP_REL.to_owned(),
            base_root.join(LINUX_RELEASE_BUNDLE_LIBAPP_REL),
        ),
        (
            LINUX_RELEASE_BUNDLE_LIBTONALANG_REL.to_owned(),
            base_root.join(LINUX_RELEASE_BUNDLE_LIBTONALANG_REL),
        ),
        (
            LINUX_RELEASE_BUNDLE_LIBSTUDIO_REL.to_owned(),
            base_root.join(LINUX_RELEASE_BUNDLE_LIBSTUDIO_REL),
        ),
    ];
    verify_artifacts_strictly_newer_than_source(newest_source, &bundle_artifacts)?;
    verify_posix_executable_artifacts(&bundle_artifacts[..1])?;
    verify_non_empty_byte_identical(
        &base_root.join("target/release/libtonalang.so"),
        &base_root.join(LINUX_RELEASE_BUNDLE_LIBTONALANG_REL),
    )
    .map_err(|err| format!("Linux bundle libtonalang.so drift: {err}"))?;
    verify_non_empty_byte_identical(
        &base_root.join("target/release/libtona_studio_native.so"),
        &base_root.join(LINUX_RELEASE_BUNDLE_LIBSTUDIO_REL),
    )
    .map_err(|err| format!("Linux bundle libtona_studio_native.so drift: {err}"))?;
    Ok(())
}

#[test]
fn wasm_release_bundles_are_stripped_with_zero_custom_or_name_sections() {
    let root = workspace_root();

    for budget in STRIPPED_RELEASE_WASM_BUDGETS {
        let wasm_path = root.join(budget.rel_path);
        let (byte_len, sections) = verify_stripped_wasm_file(&wasm_path).unwrap_or_else(|err| {
            panic!(
                "WASM strip/section check failed for `{}`: {err}",
                budget.rel_path
            )
        });
        verify_wasm_bundle_size_budget(budget, byte_len, sections.len())
            .unwrap_or_else(|err| panic!("WASM bundle size budget check failed: {err}"));
    }

    for (raw_rel, gz_rel) in GZIP_ARTIFACT_PAIRS {
        let raw_path = root.join(raw_rel);
        let gz_path = root.join(gz_rel);
        verify_gzip_pair(&raw_path, &gz_path)
            .unwrap_or_else(|err| panic!("GZIP integrity check failed for `{gz_rel}`: {err}"));
        let br_rel = format!("{raw_rel}{BROTLI_SUFFIX}");
        let br_path = root.join(&br_rel);
        verify_brotli_pair(&raw_path, &br_path)
            .unwrap_or_else(|err| panic!("Brotli integrity check failed for `{br_rel}`: {err}"));
    }
}

#[test]
fn web_bundles_and_server_ffi_library_are_byte_identical() {
    let root = workspace_root();
    let web_dir = root.join(TONA_WEB_DIR_REL);
    let build_web_dir = root.join(TONA_BUILD_WEB_DIR_REL);

    verify_clean_build_web_root(&build_web_dir)
        .unwrap_or_else(|err| panic!("tona/build/web hygiene check failed: {err}"));

    for rel_file in TONA_SYNCED_WEB_FILES {
        let src_path = web_dir.join(rel_file);
        let dst_path = build_web_dir.join(rel_file);
        verify_non_empty_byte_identical(&src_path, &dst_path).unwrap_or_else(|err| {
            panic!("web bundle drift on `{rel_file}`: {err}");
        });
    }

    let debug_rel = debug_libtonalang_rel();
    let debug_so = root.join(&debug_rel);
    let server_tmp_so = server_tmp_ffi_dylib_path();
    verify_non_empty_byte_identical(&debug_so, &server_tmp_so).unwrap_or_else(|err| {
        panic!(
            "server FFI library drift between `{debug_rel}` and `{}`: {err}",
            server_tmp_so.display()
        );
    });
}

#[test]
fn whole_repo_min_artifact_mtime_strictly_exceeds_max_source_mtime() {
    let root = workspace_root();
    let newest_source =
        collect_newest_source(&root, &SOURCE_WALK_DIRS_REL, &SOURCE_SINGLE_FILES_REL)
            .unwrap_or_else(|err| panic!("failed collecting repository source mtimes: {err}"));

    let mut native_exec_paths: Vec<(String, PathBuf)> = native_repo_artifacts_rel()
        .into_iter()
        .map(|rel| {
            let full = root.join(&rel);
            (rel, full)
        })
        .collect();
    let server_tmp_so = server_tmp_ffi_dylib_path();
    native_exec_paths.push((server_tmp_so.display().to_string(), server_tmp_so));

    let mut artifact_paths = native_exec_paths.clone();
    artifact_paths.extend(
        REQUIRED_FRESH_WEB_AND_SDK_ARTIFACTS_REL
            .iter()
            .map(|rel| ((*rel).to_owned(), root.join(rel))),
    );

    let oldest_artifact =
        verify_artifacts_strictly_newer_than_source(&newest_source, &artifact_paths)
            .unwrap_or_else(|err| panic!("whole-repo artifact freshness gate failed: {err}"));
    verify_posix_executable_artifacts(&native_exec_paths)
        .unwrap_or_else(|err| panic!("native artifact executable-permission gate failed: {err}"));
    if cfg!(target_os = "linux") {
        verify_linux_release_bundle_parity_and_freshness(&root, &newest_source).unwrap_or_else(
            |err| panic!("Linux release bundle freshness/parity gate failed: {err}"),
        );
    }

    assert!(
        oldest_artifact.mtime_ns > newest_source.mtime_ns,
        "oldest artifact `{}` ({}) must strictly exceed newest source `{}` ({})",
        oldest_artifact.label,
        oldest_artifact.mtime_ns,
        newest_source.label,
        newest_source.mtime_ns
    );
}

mod synthetic_guards;
