use std::{
    fs,
    path::{Path, PathBuf},
};

use sha2::{Digest, Sha256};

use super::{parse_toml_table_section, workspace_root};

const CONFIDENTIALITY_SKIP_DIRS: &[&str] = &[
    ".git",
    ".agents",
    "target",
    "node_modules",
    "third_party",
    ".dart_tool",
    "ephemeral",
    "build",
    "dist",
    "out",
    "pkg",
];
const CONFIDENTIALITY_SKIP_REL_DIRS: &[&str] = &[
    "tona/linux/flutter/ephemeral",
    "tona/macos/Flutter/ephemeral",
    "tona/windows/flutter/ephemeral",
    "tona/macos/Pods",
];
const CONFIDENTIALITY_TEXT_EXTS: &[&str] = &[
    "rs", "py", "ts", "tsx", "mts", "cts", "js", "mjs", "cjs", "dart", "md", "toml", "yaml", "yml",
    "json", "sh", "wgsl", "wesl", "html", "css", "tona", "vs",
];

const CONFIDENTIAL_HASH_SALT: &[u8] = b"tona-confidentiality-v1:";
const BANNED_TOKEN_SHA256_HI64: &[u64] = &[0xe5fb_f6f4_15b0_e0ba];

// Immutable v1 domain-separation salt preserving pre-hashed confidential digests.
const LEGACY_V1_CONFIDENTIAL_HASH_SALT: &[u8] = b"vibevy-confidentiality-v1:";
const LEGACY_V1_BANNED_TOKEN_SHA256_HI64: &[u64] = &[
    0x1e1c_9076_d1e8_6a86,
    0x2c17_a9c6_7148_87bf,
    0x31b2_dc44_ad00_b7ee,
    0x381c_9e75_499e_bb2a,
    0x5577_c3ba_0c5b_bd50,
    0x5bb5_a111_68ee_745f,
    0x5bf2_e288_063b_ca08,
    0x76dc_5ea0_9099_e85b,
    0x7da0_1dcf_b8d7_ae63,
    0x83eb_4aa3_08ed_b927,
    0x92ab_e671_ba52_e079,
    0x98f0_a4e1_4d34_fb93,
    0xa700_15f9_c725_eacd,
    0xa820_24ee_7f54_29ba,
    0xbe6c_e7ff_cdc4_98b0,
    0xbf53_76b2_0c1f_f683,
    0xd665_04dc_a563_d2c9,
    0xd8df_fd78_a22e_2c2a,
    0xe77a_0e9c_28a0_4e81,
    0xfe88_153a_ee33_48e0,
];

fn hash_token_hi64(salt: &[u8], candidate: &str) -> u64 {
    let mut h = Sha256::new();
    h.update(salt);
    h.update(candidate.as_bytes());
    let d = h.finalize();
    u64::from_be_bytes([d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]])
}

fn is_banned_token(candidate: &str) -> bool {
    if candidate.is_empty() {
        return false;
    }
    BANNED_TOKEN_SHA256_HI64.contains(&hash_token_hi64(CONFIDENTIAL_HASH_SALT, candidate))
        || LEGACY_V1_BANNED_TOKEN_SHA256_HI64.contains(&hash_token_hi64(
            LEGACY_V1_CONFIDENTIAL_HASH_SALT,
            candidate,
        ))
}

fn find_banned_token_in_line(line: &str) -> Option<String> {
    let low = line.to_ascii_lowercase();
    for span in low
        .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '/' | '_' | '.' | '-'))
        .filter(|s| !s.is_empty())
    {
        let trimmed = span.trim_matches(['/', '_', '.', '-']);
        if is_banned_token(trimmed) {
            return Some(trimmed.to_string());
        }
        let sb = span.as_bytes();
        let mut segs = Vec::new();
        let mut k = 0;
        while k < sb.len() {
            if sb[k].is_ascii_alphanumeric() {
                let mut m = k + 1;
                while m < sb.len() && sb[m].is_ascii_alphanumeric() {
                    m += 1;
                }
                segs.push((k, m));
                k = m;
            } else {
                k += 1;
            }
        }
        for a in 0..segs.len() {
            for w in 1..=3 {
                if let Some(&(_, end)) = segs.get(a + w - 1) {
                    let slice = &span[segs[a].0..end];
                    if is_banned_token(slice) {
                        return Some(slice.to_string());
                    }
                }
            }
        }
    }
    None
}

fn should_scan_confidentiality_file(rel: &Path) -> bool {
    rel.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| CONFIDENTIALITY_TEXT_EXTS.contains(&ext))
}

pub fn find_windows_users_path(text: &str) -> Option<&str> {
    let bytes = text.as_bytes();
    let sep_len = |idx: usize| -> Option<usize> {
        match bytes.get(idx).copied() {
            Some(b'/') => Some(1),
            Some(b'\\') => {
                if bytes.get(idx + 1) == Some(&b'\\') {
                    Some(2)
                } else {
                    Some(1)
                }
            }
            _ => None,
        }
    };
    for off in 0..bytes.len() {
        if !bytes[off].is_ascii_alphabetic() || bytes.get(off + 1) != Some(&b':') {
            continue;
        }
        let Some(s1) = sep_len(off + 2) else {
            continue;
        };
        let u_start = off + 2 + s1;
        let Some(users_slice) = bytes.get(u_start..u_start + 5) else {
            continue;
        };
        if !users_slice.eq_ignore_ascii_case(b"users") {
            continue;
        }
        let Some(s2) = sep_len(u_start + 5) else {
            continue;
        };
        if let Some(matched) = text.get(off..u_start + 5 + s2) {
            return Some(matched);
        }
    }
    None
}

fn collect_confidentiality_leaks(root: &Path, dir: &Path, leaks: &mut Vec<String>) {
    let entries = fs::read_dir(dir)
        .unwrap_or_else(|err| panic!("Failed to read directory {}: {err}", dir.display()));
    let mut paths: Vec<PathBuf> = entries.map(|e| e.expect("dir entry").path()).collect();
    paths.sort();

    for path in paths {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let rel = path.strip_prefix(root).expect("path inside root");
        if path.is_dir() {
            let skip = CONFIDENTIALITY_SKIP_DIRS.contains(&name)
                || name.starts_with("target_")
                || CONFIDENTIALITY_SKIP_REL_DIRS
                    .iter()
                    .any(|p| rel == Path::new(p));
            if !skip {
                collect_confidentiality_leaks(root, &path, leaks);
            }
            continue;
        }
        if !should_scan_confidentiality_file(rel) {
            continue;
        }
        let Ok(content) = fs::read_to_string(&path) else {
            continue;
        };
        for (idx, line) in content.lines().enumerate() {
            if let Some(matched) = find_banned_token_in_line(line) {
                leaks.push(format!(
                    "{}:{}: matched `{matched}`",
                    rel.display(),
                    idx + 1
                ));
            }
            if let Some(win_path) = find_windows_users_path(line) {
                leaks.push(format!(
                    "{}:{}: leaked Windows user path `{win_path}`",
                    rel.display(),
                    idx + 1
                ));
            }
        }
    }
}

#[test]
fn repository_sources_and_docs_contain_zero_confidential_leaks() {
    let root = workspace_root();
    if root.join(".git").exists() {
        let ls = std::process::Command::new("git")
            .args(["ls-files", "--"])
            .args(CONFIDENTIALITY_SKIP_REL_DIRS)
            .current_dir(&root)
            .output()
            .expect("git ls-files ephemeral");
        assert!(
            ls.status.success() && ls.stdout.is_empty(),
            "Tracked ephemeral files: {:?}",
            String::from_utf8_lossy(&ls.stdout)
        );
    }
    let mut leaks = Vec::new();
    collect_confidentiality_leaks(&root, &root, &mut leaks);
    let npm_pkg_dir = root.join("examples/web_embedding/pkg");
    if npm_pkg_dir.is_dir() {
        collect_confidentiality_leaks(&root, &npm_pkg_dir, &mut leaks);
    }
    assert!(
        leaks.is_empty(),
        "Confidentiality leaks:\n{}",
        leaks.join("\n")
    );
}

#[test]
fn confidentiality_scanner_detects_synthetic_leak_and_notices_exist() {
    let temp = tempfile::tempdir().expect("create tempdir");
    let sentinel = format!("{}{}", "tonasynthetic", "confidentialsentinel");
    fs::write(temp.path().join("leak.rs"), format!("// {sentinel}\n")).expect("write leak.rs");
    fs::write(temp.path().join("leak.d.mts"), format!("// {sentinel}\n"))
        .expect("write leak.d.mts");
    let win_backslash = format!("{}:{}{}{}", 'C', '\\', "Users", "\\alice\\work\\lib.rs");
    let win_slash = format!("{}:{}{}{}", 'd', '/', "users", "/bob/work/lib.rs");
    fs::write(
        temp.path().join("win_paths.rs"),
        format!("const A: &str = r\"{win_backslash}\";\nconst B: &str = \"{win_slash}\";\n"),
    )
    .expect("write win_paths.rs");
    let mut leaks = Vec::new();
    collect_confidentiality_leaks(temp.path(), temp.path(), &mut leaks);
    assert_eq!(
        leaks.len(),
        4,
        "Expected 4 synthetic leaks (2 tokens + 2 Windows paths), got: {leaks:?}"
    );

    let root = workspace_root();
    for rel in [
        "THIRD_PARTY_NOTICES.md",
        "SECURITY.md",
        "assets/fonts/OFL.txt",
    ] {
        let content = fs::read_to_string(root.join(rel))
            .unwrap_or_else(|err| panic!("Expected {rel} to exist: {err}"));
        assert!(!content.trim().is_empty(), "{rel} must not be empty");
    }
    let vs_toml = fs::read_to_string(root.join("crates/tonalang/Cargo.toml"))
        .expect("read tonalang Cargo.toml");
    assert!(
        !vs_toml.contains("audio_engine/vst3"),
        "crates/tonalang/Cargo.toml must not enable audio_engine/vst3"
    );
}

#[test]
fn default_tonalang_cargo_tree_has_zero_lgpl_server_or_plugin_crates() {
    let root = workspace_root();
    let vs_toml = fs::read_to_string(root.join("crates/tonalang/Cargo.toml"))
        .expect("read crates/tonalang/Cargo.toml");
    let features = parse_toml_table_section(&vs_toml, "[features]");
    let default_feats = features
        .arrays
        .get("default")
        .expect("tonalang [features] must define `default`");
    assert!(
        !default_feats
            .iter()
            .any(|f| f == "mp3" || f == "server" || f == "flm"),
        "tonalang `default` must keep `mp3`, `server`, and `flm` opt-in: {default_feats:?}"
    );
    let native_codecs = features
        .arrays
        .get("native-codecs")
        .expect("tonalang [features] must define `native-codecs`");
    assert!(
        !native_codecs.iter().any(|f| f.contains("mp3")),
        "tonalang `native-codecs` must keep `mp3` opt-in: {native_codecs:?}"
    );
    assert_eq!(
        features.arrays.get("mp3").map(Vec::as_slice),
        Some(&[String::from("audio_engine/mp3")][..]),
        "tonalang must expose explicit opt-in `mp3 = [\"audio_engine/mp3\"]`"
    );

    let output = std::process::Command::new("cargo")
        .args(["tree", "-p", "tonalang", "-e", "normal,build"])
        .current_dir(&root)
        .output()
        .expect("run `cargo tree -p tonalang -e normal,build`");
    assert!(
        output.status.success(),
        "`cargo tree -p tonalang -e normal,build` failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let tree = String::from_utf8_lossy(&output.stdout);
    for banned in [
        "mp3lame-sys",
        "mp3lame-encoder",
        "axum v",
        "hyper v",
        "tokio v",
        "vst3-sys",
        "rusty_link",
        "agy-bridge",
        "libusb1-sys",
        "rusb v",
        "cxx-build v",
    ] {
        assert!(
            !tree.contains(banned),
            "default `cargo add tonalang` dependency tree must not pull `{banned}`:\n{tree}"
        );
    }

    let nostd_out = std::process::Command::new("cargo")
        .args([
            "tree",
            "-p",
            "tonband",
            "--no-default-features",
            "-e",
            "normal,build",
        ])
        .current_dir(&root)
        .output()
        .expect("run `cargo tree -p tonband --no-default-features -e normal,build`");
    assert!(
        nostd_out.status.success(),
        "`cargo tree -p tonband --no-default-features` failed:\n{}",
        String::from_utf8_lossy(&nostd_out.stderr)
    );
    let nostd_tree = String::from_utf8_lossy(&nostd_out.stdout);
    for banned in ["libusb1-sys", "rusb v", "cxx-build v"] {
        assert!(
            !nostd_tree.contains(banned),
            "`tonband --no-default-features` must not pull `{banned}`:\n{nostd_tree}"
        );
    }
}

fn build_default_feature_tona_render(root: &Path, scratch_dir: &Path) -> PathBuf {
    let isolated = scratch_dir.join(if cfg!(windows) {
        "tona-render.exe"
    } else {
        "tona-render"
    });
    if !cfg!(feature = "mp3") {
        let prebuilt = PathBuf::from(env!("CARGO_BIN_EXE_tona-render"));
        fs::copy(&prebuilt, &isolated).expect("copy prebuilt default-feature tona-render binary");
        return isolated;
    }
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let args = [
        "build",
        "--offline",
        "-j",
        "4",
        "-p",
        "tonalang",
        "--bin",
        "tona-render",
        "--message-format=json",
    ];
    let out = std::process::Command::new(cargo)
        .args(args)
        .env("CARGO_INCREMENTAL", "0")
        .current_dir(root)
        .output()
        .expect("build default-feature tona-render");
    assert!(
        out.status.success(),
        "build failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let exe = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str::<serde_json::Value>(l).expect("valid cargo json"))
        .find(|v| v["reason"] == "compiler-artifact" && v["target"]["name"] == "tona-render")
        .and_then(|v| v["executable"].as_str().map(PathBuf::from))
        .expect("cargo json output must include tona-render executable path");
    fs::copy(&exe, &isolated).expect("copy default-feature tona-render binary");
    isolated
}

#[test]
fn default_feature_tona_render_cli_roundtrip() {
    let root = workspace_root();
    let temp = tempfile::tempdir().expect("create tempdir");
    let bin = build_default_feature_tona_render(&root, temp.path());
    let vs = temp.path().join("probe.tona");
    fs::write(
        &vs,
        r#"bpm: 120
lead = Sine(gain: -12db)
bass = Triangle(gain: -14db)
#intro 1bar {
    lead [C4 E4 G4 C5]
}
#outro 1bar {
    lead [G4 E4 C4 G3]
    bass [C2 _ G2 _]
}
song {
    #intro
    #outro
}
"#,
    )
    .expect("write probe.tona");
    let run = |args: &[&str]| {
        std::process::Command::new(&bin)
            .arg(&vs)
            .args(args)
            .output()
            .expect("run tona-render")
    };
    for (name, magic) in [
        ("out.wav", &b"RIFF"[..]),
        ("out.flac", b"fLaC"),
        ("out.ogg", b"OggS"),
    ] {
        let p = temp.path().join(name);
        let res = run(&["-o", p.to_str().expect("utf8 path")]);
        assert!(res.status.success(), "{name}: {res:?}");
        let bytes = fs::read(&p).expect("read rendered audio");
        assert!(bytes.len() > 256 && bytes.starts_with(magic), "{name}");
        if name == "out.ogg" {
            assert!(
                bytes.windows(4).any(|w| w == b"FLAC"),
                "expected Ogg-FLAC stream"
            );
        }
    }
    for bad_args in [
        &["-o", "disabled.mp3"][..],
        &["-o", "spool.mp3", "--target-lufs", "-14"][..],
        &["--export-melody", "sub/mel.mp3"][..],
    ] {
        let res = std::process::Command::new(&bin)
            .arg(&vs)
            .args(bad_args)
            .current_dir(temp.path())
            .output()
            .expect("run tona-render rejected mp3");
        let stderr = String::from_utf8_lossy(&res.stderr);
        assert!(
            !res.status.success() && stderr.contains("--features mp3"),
            "{stderr}"
        );
        assert!(
            !temp.path().join(bad_args[1]).exists(),
            "{} left orphan",
            bad_args[1]
        );
    }
    assert!(!temp.path().join("spool.loudness-spool.f32").exists());
    assert!(
        !temp.path().join("sub").exists(),
        "sub/mel.mp3 left orphan dir or sidecars"
    );

    let listen_dir = temp.path().join("listen_dir");
    let listen_res = run(&["--listen", listen_dir.to_str().expect("utf8 path")]);
    assert!(listen_res.status.success(), "{listen_res:?}");
    assert!(listen_dir.join("listen_report.json").is_file());
    let md = fs::read_to_string(listen_dir.join("listen_report.md")).expect("read listen md");
    assert!(md.contains("01_intro.flac") && md.contains("02_outro.flac") && !md.contains(".mp3"));
    for sec in ["01_intro.flac", "02_outro.flac"] {
        let b = fs::read(listen_dir.join("sections").join(sec)).expect("read section flac");
        assert!(b.len() > 256 && b.starts_with(b"fLaC"), "{sec}");
    }
}
