//! Synthetic unit guards for WASM stripping, byte-drift, stale mtimes, and manifest invariants.

use std::{
    fs::{self, FileTimes},
    time::{Duration, UNIX_EPOCH},
};

use tempfile::tempdir;

use super::*;

#[test]
fn guards_reject_synthetic_custom_section_byte_drift_and_stale_mtime() {
    let dir = tempdir().expect("create synthetic guard tempdir");

    // 1. Synthetic WASM module with custom `"name"` section (`section_id = 0`) must fail,
    //    while stripped standard-only WASM module (`section_id = 1`) must pass.
    let mut unstripped_wasm = Vec::from(WASM_MAGIC_AND_VERSION);
    unstripped_wasm.extend_from_slice(&[WASM_TYPE_SECTION_ID, 0x01, 0x00]);
    unstripped_wasm.extend_from_slice(&[
        WASM_CUSTOM_SECTION_ID,
        0x07,
        0x04,
        b'n',
        b'a',
        b'm',
        b'e',
        0xaa,
        0xbb,
    ]);
    let unstripped_path = dir.path().join("unstripped_with_name.wasm");
    fs::write(&unstripped_path, &unstripped_wasm).expect("write unstripped synthetic wasm");
    let custom_err = verify_stripped_wasm_file(&unstripped_path)
        .expect_err("WASM with custom `name` section must be rejected");
    assert!(
        custom_err.contains("\"name\""),
        "expected error diagnostic to name custom section `\"name\"`, got: {custom_err}"
    );

    let mut stripped_wasm = Vec::from(WASM_MAGIC_AND_VERSION);
    stripped_wasm.extend_from_slice(&[WASM_TYPE_SECTION_ID, 0x01, 0x00]);
    let stripped_path = dir.path().join("clean_stripped.wasm");
    fs::write(&stripped_path, &stripped_wasm).expect("write clean stripped synthetic wasm");
    let (_, clean_sections) =
        verify_stripped_wasm_file(&stripped_path).expect("clean stripped WASM must pass");
    assert_eq!(clean_sections.len(), 1);

    let win_bs = [&b"C:"[..], b"\\Users\\builder\\work\\src\\lib.rs"].concat();
    let win_fs = [&b"d:"[..], b"/users/alice/work/src/lib.rs"].concat();
    for (file_stem, leaked_payload, expected_marker) in [
        (
            "leaked_usr_local_path.wasm",
            &b"/usr/local/workstation/src/lib.rs"[..],
            "/usr/local/",
        ),
        (
            "leaked_home_path.wasm",
            &b"/home/runner/work/tona/src/lib.rs"[..],
            "/home/",
        ),
        (
            "leaked_users_path.wasm",
            &b"/Users/builder/work/tona/src/lib.rs"[..],
            "/Users/",
        ),
        ("leaked_win_bs.wasm", win_bs.as_slice(), "Users"),
        ("leaked_win_fs.wasm", win_fs.as_slice(), "users"),
    ] {
        let mut leaked_wasm = Vec::from(WASM_MAGIC_AND_VERSION);
        leaked_wasm.extend_from_slice(&[WASM_TYPE_SECTION_ID, 0x01, 0x00]);
        let payload_len_u8 = u8::try_from(leaked_payload.len()).expect("short synthetic payload");
        leaked_wasm.push(WASM_DATA_SECTION_ID);
        leaked_wasm.push(payload_len_u8);
        leaked_wasm.extend_from_slice(leaked_payload);
        let leaked_path = dir.path().join(file_stem);
        fs::write(&leaked_path, &leaked_wasm).expect("write synthetic leaked-path wasm");
        let leak_err = verify_stripped_wasm_file(&leaked_path)
            .expect_err("stripped WASM leaking workstation path in data section must be rejected");
        assert!(
            leak_err.contains(expected_marker),
            "expected workstation path diagnostic `{expected_marker}`, got: {leak_err}"
        );
    }

    let synth_budget = STRIPPED_RELEASE_WASM_BUDGETS[0];
    let over_budget_err =
        verify_wasm_bundle_size_budget(synth_budget, synth_budget.max_bytes + 1, 10)
            .expect_err("bundle exceeding max_bytes budget must be rejected");
    assert!(
        over_budget_err.contains(TONARACK_BG_WASM_REL),
        "expected budget error to name `{TONARACK_BG_WASM_REL}`, got: {over_budget_err}"
    );
    verify_wasm_bundle_size_budget(synth_budget, synth_budget.max_bytes, 10)
        .expect("bundle at exact max_bytes budget must pass");

    // 2. Byte-identity helper must reject a 1-byte mismatch and accept exact matches.
    let left_bundle = dir.path().join("left_worker.js");
    let right_bundle = dir.path().join("right_worker.js");
    fs::write(&left_bundle, b"self.TONA_REV = 1;\n").expect("write left bundle");
    fs::write(&right_bundle, b"self.TONA_REV = 2;\n").expect("write right bundle");
    let drift_err = verify_non_empty_byte_identical(&left_bundle, &right_bundle)
        .expect_err("1-byte bundle drift must be rejected");
    assert!(
        drift_err.contains("byte offset 16"),
        "expected exact differing byte offset in diagnostic, got: {drift_err}"
    );

    // 3. Freshness helper must reject both equal (`==`) and older (`<`) artifact mtimes.
    let synth_src_dir = dir.path().join("crates");
    fs::create_dir_all(&synth_src_dir).expect("create synthetic crates dir");
    let synth_src = synth_src_dir.join("lib.rs");
    let synth_art = dir.path().join("artifact.so");
    fs::write(&synth_src, b"pub const VERSION: u32 = 1;\n").expect("write synthetic source");
    fs::write(&synth_art, b"\x7fELF-synthetic-binary").expect("write synthetic artifact");

    let t_source = UNIX_EPOCH + Duration::from_secs(SYNTHETIC_SOURCE_EPOCH_SECS);
    let t_older = UNIX_EPOCH + Duration::from_secs(SYNTHETIC_OLDER_EPOCH_SECS);
    let t_newer = UNIX_EPOCH + Duration::from_secs(SYNTHETIC_NEWER_EPOCH_SECS);

    fs::OpenOptions::new()
        .write(true)
        .open(&synth_src)
        .expect("open synthetic source")
        .set_times(FileTimes::new().set_modified(t_source))
        .expect("set synthetic source mtime");

    for stale_time in [t_older, t_source] {
        fs::OpenOptions::new()
            .write(true)
            .open(&synth_art)
            .expect("open synthetic artifact")
            .set_times(FileTimes::new().set_modified(stale_time))
            .expect("set stale synthetic artifact mtime");
        let newest = collect_newest_source(dir.path(), &["crates"], &[])
            .expect("collect synthetic newest source");
        let stale_err = verify_artifacts_strictly_newer_than_source(
            &newest,
            &[("artifact.so".to_owned(), synth_art.clone())],
        )
        .expect_err("artifact with mtime <= source mtime must be rejected");
        assert!(
            stale_err.contains("artifact.so") && stale_err.contains("crates/lib.rs"),
            "stale diagnostic must name both artifact and newest source: {stale_err}"
        );
    }

    fs::OpenOptions::new()
        .write(true)
        .open(&synth_art)
        .expect("open synthetic artifact")
        .set_times(FileTimes::new().set_modified(t_newer))
        .expect("set fresh synthetic artifact mtime");
    let newest = collect_newest_source(dir.path(), &["crates"], &[])
        .expect("collect synthetic newest source");
    let fresh_oldest = verify_artifacts_strictly_newer_than_source(
        &newest,
        &[("artifact.so".to_owned(), synth_art)],
    )
    .expect("strictly newer artifact mtime must pass");
    assert!(fresh_oldest.mtime_ns > newest.mtime_ns);

    // 4. build/web root hygiene helper must reject stray `.mp3` files and root `out` symlinks.
    let synth_build_web = dir.path().join("synth_build_web");
    fs::create_dir_all(&synth_build_web).expect("create synthetic build/web");
    fs::write(synth_build_web.join("index.html"), b"<!doctype html>").expect("write index.html");
    fs::write(
        synth_build_web.join("main.dart.wasm"),
        WASM_MAGIC_AND_VERSION,
    )
    .expect("write main.dart.wasm");
    verify_clean_build_web_root(&synth_build_web).expect("clean build/web must pass");

    let stray_mp3 = synth_build_web.join("leftover_render.mp3");
    fs::write(&stray_mp3, b"ID3-stray").expect("write stray mp3");
    let mp3_err = verify_clean_build_web_root(&synth_build_web)
        .expect_err("stray root .mp3 in build/web must be rejected");
    assert!(
        mp3_err.contains("leftover_render.mp3"),
        "expected stray .mp3 diagnostic, got: {mp3_err}"
    );
    fs::remove_file(&stray_mp3).expect("remove stray mp3");

    let stray_html = synth_build_web.join("modular_synth.html");
    fs::write(&stray_html, b"<!doctype html>").expect("write stray modular_synth.html");
    let html_err = verify_clean_build_web_root(&synth_build_web)
        .expect_err("stray modular_synth.html in build/web must be rejected");
    assert!(
        html_err.contains("modular_synth.html"),
        "expected modular_synth.html diagnostic, got: {html_err}"
    );
    fs::remove_file(&stray_html).expect("remove stray modular_synth.html");

    #[cfg(unix)]
    {
        let stray_link = synth_build_web.join("out");
        std::os::unix::fs::symlink(dir.path(), &stray_link).expect("create synthetic out symlink");
        let link_err = verify_clean_build_web_root(&synth_build_web)
            .expect_err("root `out` symlink in build/web must be rejected");
        assert!(
            link_err.contains("stray symlink `out`"),
            "expected stray symlink diagnostic, got: {link_err}"
        );
        fs::remove_file(&stray_link).expect("remove synthetic out symlink");

        let fonts_dir = synth_build_web.join("assets/fonts");
        let shaders_dir = synth_build_web.join("assets/shaders");
        fs::create_dir_all(&fonts_dir).expect("create nested assets/fonts");
        fs::create_dir_all(&shaders_dir).expect("create nested assets/shaders");
        let nested_font_link = fonts_dir.join("fonts");
        let nested_shader_link = shaders_dir.join("shaders");
        std::os::unix::fs::symlink(dir.path(), &nested_font_link)
            .expect("create nested fonts symlink");
        std::os::unix::fs::symlink(dir.path(), &nested_shader_link)
            .expect("create nested shaders symlink");
        let nested_err = verify_clean_build_web_root(&synth_build_web)
            .expect_err("nested symlinks inside build/web must be rejected");
        assert!(
            nested_err.contains("assets/fonts/fonts")
                && nested_err.contains("assets/shaders/shaders"),
            "expected nested symlink diagnostics, got: {nested_err}"
        );
        fs::remove_file(&nested_font_link).expect("remove nested fonts symlink");
        fs::remove_file(&nested_shader_link).expect("remove nested shaders symlink");
    }
    verify_clean_build_web_root(&synth_build_web)
        .expect("build/web must pass after removing stray files and symlinks");

    // 4b. build/web root hygiene helper must reject CDN `flutter_bootstrap.js` lacking local CanvasKit.
    let synth_bootstrap = synth_build_web.join("flutter_bootstrap.js");
    fs::write(
        &synth_bootstrap,
        b"_flutter.loader.load({config:{\"canvasKitBaseUrl\":\"https://www.gstatic.com/flutter-canvaskit/\"}});",
    )
    .expect("write CDN flutter_bootstrap.js");
    let cdn_err = verify_clean_build_web_root(&synth_build_web)
        .expect_err("CDN flutter_bootstrap.js without useLocalCanvasKit must be rejected");
    assert!(
        cdn_err.contains("useLocalCanvasKit"),
        "expected useLocalCanvasKit diagnostic, got: {cdn_err}"
    );
    fs::write(
        &synth_bootstrap,
        b"_flutter.loader.load({config:{\"renderer\":\"skwasm\",\"useLocalCanvasKit\":true}});",
    )
    .expect("write local-CanvasKit flutter_bootstrap.js");
    verify_clean_build_web_root(&synth_build_web)
        .expect("flutter_bootstrap.js with useLocalCanvasKit:true must pass");

    // 5. Manifest completeness invariants: all 8 worker JS scripts, 9 GZIP pairs, dual Node+Worklet
    //    SDK outputs, and `src/sdk` + `finalize_tonband_wasm_pkg.mjs` sources are covered.
    for worker_js in [
        "live_session_bridge.js",
        "sw.js",
        "telemetry_decoder.js",
        "tonband.js",
        "tona_rust_worklet.js",
        "tona_studio_worker.js",
        "wasm_plugin_host.js",
        "web_video_muxer.js",
    ] {
        assert!(TONA_SYNCED_WEB_FILES.contains(&worker_js), "{worker_js}");
        let web_rel = format!("tona/web/{worker_js}");
        let build_rel = format!("tona/build/web/{worker_js}");
        assert!(REQUIRED_FRESH_WEB_AND_SDK_ARTIFACTS_REL.contains(&web_rel.as_str()));
        assert!(REQUIRED_FRESH_WEB_AND_SDK_ARTIFACTS_REL.contains(&build_rel.as_str()));
    }
    for (raw_rel, gz_rel) in GZIP_ARTIFACT_PAIRS {
        assert!(
            REQUIRED_FRESH_WEB_AND_SDK_ARTIFACTS_REL.contains(&raw_rel),
            "{raw_rel}"
        );
        assert!(
            REQUIRED_FRESH_WEB_AND_SDK_ARTIFACTS_REL.contains(&gz_rel),
            "{gz_rel}"
        );
        let br_rel = format!("{raw_rel}{BROTLI_SUFFIX}");
        assert!(
            REQUIRED_FRESH_WEB_AND_SDK_ARTIFACTS_REL.contains(&br_rel.as_str()),
            "{br_rel}"
        );
    }
    for sdk_rel in [
        "examples/web_embedding/pkg/tonband_wasm.node.mjs",
        "examples/web_embedding/pkg/tonband_wasm.node.d.mts",
        "examples/web_embedding/pkg/worklet.mjs",
        "examples/web_embedding/pkg/worklet.d.mts",
        "examples/web_embedding/pkg/worklet.mjs.br",
        "examples/web_embedding/pkg/worklet.mjs.gz",
    ] {
        assert!(
            REQUIRED_FRESH_WEB_AND_SDK_ARTIFACTS_REL.contains(&sdk_rel),
            "{sdk_rel}"
        );
    }
    // 5b. Brotli verifier must reject corrupt streams and accept valid compressed sidecars.
    let br_raw = dir.path().join("probe_br.js");
    let br_file = dir.path().join("probe_br.js.br");
    fs::write(&br_raw, b"export const ok = true;\n").expect("write brotli probe raw");
    fs::write(&br_file, b"not-valid-brotli").expect("write corrupt brotli probe");
    let br_err =
        verify_brotli_pair(&br_raw, &br_file).expect_err("corrupt .br sidecar must be rejected");
    assert!(
        br_err.contains("brotli round-trip verification failed"),
        "expected brotli diagnostic, got: {br_err}"
    );
    let br_encode_status = Command::new(NODE_BIN)
        .arg("-e")
        .arg(
            r#"
const fs = require("node:fs");
const zlib = require("node:zlib");
fs.writeFileSync(process.argv[2], zlib.brotliCompressSync(fs.readFileSync(process.argv[1])));
"#,
        )
        .arg(&br_raw)
        .arg(&br_file)
        .status()
        .expect("spawn node to encode valid brotli probe");
    assert!(
        br_encode_status.success(),
        "node brotli probe encode failed"
    );
    verify_brotli_pair(&br_raw, &br_file).expect("valid brotli sidecar must pass");
    assert!(SOURCE_WALK_DIRS_REL.contains(&"src/sdk"));
    assert!(SOURCE_SINGLE_FILES_REL.contains(&"scripts/finalize_tonband_wasm_pkg.mjs"));

    // 6. POSIX execute-bit and Linux release bundle freshness/byte-identity guards.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let exec_probe = dir.path().join("probe_tona_bin");
        fs::write(&exec_probe, b"\x7fELF-probe").expect("write exec probe");
        fs::set_permissions(&exec_probe, fs::Permissions::from_mode(0o600))
            .expect("chmod 0600 exec probe");
        let perm_err = verify_posix_executable_artifacts(&[(
            "target/release/tona-fmt".to_owned(),
            exec_probe.clone(),
        )])
        .expect_err("0600 native binary must be rejected");
        assert!(
            perm_err.contains("0o600") && perm_err.contains("chmod 755"),
            "expected mode 0o600 + chmod 755 diagnostic, got: {perm_err}"
        );
        fs::set_permissions(&exec_probe, fs::Permissions::from_mode(0o755))
            .expect("chmod 0755 exec probe");
        verify_posix_executable_artifacts(&[("target/release/tona-fmt".to_owned(), exec_probe)])
            .expect("0755 native binary must pass");

        let bundle_root = dir.path().join("linux_bundle_case");
        fs::create_dir_all(bundle_root.join("crates")).expect("create bundle crates");
        let bundle_src = bundle_root.join("crates/lib.rs");
        fs::write(&bundle_src, b"pub const REV: u32 = 2;\n").expect("write bundle src");
        fs::OpenOptions::new()
            .write(true)
            .open(&bundle_src)
            .expect("open bundle src")
            .set_times(FileTimes::new().set_modified(t_source))
            .expect("set bundle src mtime");
        let bundle_newest = collect_newest_source(&bundle_root, &["crates"], &[])
            .expect("collect bundle newest source");

        // Absent bundle directory is a clean no-op.
        verify_linux_release_bundle_parity_and_freshness(&bundle_root, &bundle_newest)
            .expect("absent Linux bundle dir must pass");

        let rel_dir = bundle_root.join("target/release");
        let b_lib_dir = bundle_root.join("tona/build/linux/x64/release/bundle/lib");
        fs::create_dir_all(&rel_dir).expect("create target/release");
        fs::create_dir_all(&b_lib_dir).expect("create bundle/lib");

        let b_exe = bundle_root.join(LINUX_RELEASE_BUNDLE_EXE_REL);
        let b_app = bundle_root.join(LINUX_RELEASE_BUNDLE_LIBAPP_REL);
        let b_lang = bundle_root.join(LINUX_RELEASE_BUNDLE_LIBTONALANG_REL);
        let b_studio = bundle_root.join(LINUX_RELEASE_BUNDLE_LIBSTUDIO_REL);
        let r_lang = rel_dir.join("libtonalang.so");
        let r_studio = rel_dir.join("libtona_studio_native.so");

        for (p, bytes) in [
            (&b_exe, &b"\x7fELF-tona"[..]),
            (&b_app, &b"\x7fELF-libapp"[..]),
            (&b_lang, &b"\x7fELF-tonalang-stale"[..]),
            (&b_studio, &b"\x7fELF-studio-v2"[..]),
            (&r_lang, &b"\x7fELF-tonalang-v2"[..]),
            (&r_studio, &b"\x7fELF-studio-v2"[..]),
        ] {
            fs::write(p, bytes).expect("write synthetic linux bundle file");
            fs::OpenOptions::new()
                .write(true)
                .open(p)
                .expect("open synthetic linux bundle file")
                .set_times(FileTimes::new().set_modified(t_newer))
                .expect("set fresh mtime");
        }
        fs::set_permissions(&b_exe, fs::Permissions::from_mode(0o755)).expect("chmod 0755 tona");

        let drift_bundle_err =
            verify_linux_release_bundle_parity_and_freshness(&bundle_root, &bundle_newest)
                .expect_err("drifted bundle libtonalang.so must be rejected");
        assert!(
            drift_bundle_err.contains("libtonalang.so"),
            "expected libtonalang.so drift diagnostic, got: {drift_bundle_err}"
        );

        fs::write(&b_lang, b"\x7fELF-tonalang-v2").expect("sync bundle libtonalang.so");
        fs::OpenOptions::new()
            .write(true)
            .open(&b_lang)
            .expect("open synced bundle libtonalang.so")
            .set_times(FileTimes::new().set_modified(t_newer))
            .expect("set fresh synced mtime");
        verify_linux_release_bundle_parity_and_freshness(&bundle_root, &bundle_newest)
            .expect("fresh, executable, byte-identical Linux bundle must pass");
    }
}
