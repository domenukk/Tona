//! Integration tests for `M24.4` (`iter496`):
//! 1. `tona-fmt` CLI multi-file positional argument handling (`--check` and in-place format),
//!    `-h`/`--help`, `-V`/`--version`, `--` end-of-options separator, and strict unknown-flag rejection.
//! 2. Brand-free, concise built-in preset titles, categories, and descriptions in
//!    `tonalang::presets::{builtin_presets, get_presets}` while preserving all 13 preset IDs
//!    and canonical zero-warning `.tona` compositions.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{self, Command},
};

use tonalang::{
    compile,
    formatter::tona_fmt,
    presets::{builtin_presets, get_presets},
};

struct TempTargetDir {
    path: PathBuf,
}

impl TempTargetDir {
    fn new(label: &str) -> Self {
        let base = std::env::var_os("CARGO_TARGET_DIR").map_or_else(
            || {
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .parent()
                    .and_then(Path::parent)
                    .expect("tonalang manifest must sit two levels below workspace root")
                    .join("target")
            },
            PathBuf::from,
        );
        let path = base.join(format!("m24_4_tona_fmt_test_{label}_{}", process::id()));
        if path.exists() {
            fs::remove_dir_all(&path).expect("remove stale scratch directory inside target/");
        }
        fs::create_dir_all(&path).expect("create test scratch directory inside target/");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempTargetDir {
    fn drop(&mut self) {
        match fs::remove_dir_all(&self.path) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => eprintln!(
                "Warning: failed to remove scratch directory {}: {err}",
                self.path.display()
            ),
        }
    }
}

const fn tona_fmt_bin() -> &'static str {
    env!("CARGO_BIN_EXE_tona-fmt")
}

fn has_leading_bpm_prefix(desc: &str) -> bool {
    let trimmed = desc.trim_start();
    let rest = trimmed
        .strip_prefix("Peak-time ")
        .or_else(|| trimmed.strip_prefix("Peak-Time "))
        .unwrap_or(trimmed);
    let digit_count = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digit_count == 0 {
        return false;
    }
    rest[digit_count..].trim_start().starts_with("BPM")
}

#[test]
fn test_m24_4_tona_fmt_help_version_and_strict_unknown_flags() {
    for flag in ["-h", "--help"] {
        let out = Command::new(tona_fmt_bin())
            .arg(flag)
            .output()
            .expect("invoke tona-fmt help");
        assert!(
            out.status.success(),
            "`tona-fmt {flag}` must exit 0, stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            stdout.contains("Usage: tona-fmt")
                && stdout.contains("--check")
                && stdout.contains("--fix")
                && stdout.contains("--help")
                && stdout.contains("--version"),
            "`tona-fmt {flag}` stdout must document usage and flags, got: {stdout}"
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stderr),
            "",
            "`tona-fmt {flag}` must not write to stderr"
        );
    }

    for flag in ["-V", "--version"] {
        let out = Command::new(tona_fmt_bin())
            .arg(flag)
            .output()
            .expect("invoke tona-fmt version");
        assert!(
            out.status.success(),
            "`tona-fmt {flag}` must exit 0, stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        let expected = format!("tona-fmt {}", env!("CARGO_PKG_VERSION"));
        assert_eq!(stdout.trim(), expected);
        assert_eq!(String::from_utf8_lossy(&out.stderr), "");
    }

    for bad_flag in ["--unknown-flag", "-z"] {
        let out = Command::new(tona_fmt_bin())
            .arg(bad_flag)
            .output()
            .expect("invoke tona-fmt with unknown flag");
        assert_eq!(
            out.status.code(),
            Some(1),
            "`tona-fmt {bad_flag}` must exit 1"
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains(&format!("Error: unknown option '{bad_flag}'")),
            "`tona-fmt {bad_flag}` stderr must name unknown option, got: {stderr}"
        );
    }

    let no_files = Command::new(tona_fmt_bin())
        .arg("--check")
        .output()
        .expect("invoke tona-fmt --check without files");
    assert_eq!(no_files.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&no_files.stderr).contains("no input file specified"),
        "expected missing input file error on stderr"
    );
}

#[test]
fn test_m24_4_tona_fmt_multi_file_check_and_format_never_drops_early_args() {
    let dir = TempTargetDir::new("multi_file");
    let canonical = r#"bpm: 128

kick = Drum(#kick)
"#;
    let unformatted = r#"bpm: 128



kick=Drum(#kick)
"#;

    let bad_vs = dir.path().join("bad.tona");
    let good1_vs = dir.path().join("good1.tona");
    let good2_vs = dir.path().join("good2.tona");

    fs::write(&bad_vs, unformatted).expect("write bad.tona");
    fs::write(&good1_vs, canonical).expect("write good1.tona");
    fs::write(&good2_vs, canonical).expect("write good2.tona");

    // Regression check: `bad.tona` is BEFORE `good1.tona` — previously `file_path = Some(arg)`
    // silently dropped `bad.tona` and exited 0!
    let check_mixed = Command::new(tona_fmt_bin())
        .arg("--check")
        .arg(&bad_vs)
        .arg(&good1_vs)
        .output()
        .expect("invoke tona-fmt --check bad.tona good1.tona");
    assert_eq!(
        check_mixed.status.code(),
        Some(1),
        "`tona-fmt --check bad.tona good1.tona` must fail when first file is unformatted"
    );
    let mixed_stderr = String::from_utf8_lossy(&check_mixed.stderr);
    let mixed_stdout = String::from_utf8_lossy(&check_mixed.stdout);
    assert!(
        mixed_stderr.contains("bad.tona"),
        "stderr must report unformatted bad.tona, got: {mixed_stderr}"
    );
    assert!(
        mixed_stdout.contains("good1.tona"),
        "stdout must still report checking good1.tona, got: {mixed_stdout}"
    );

    // Multi-file `--check` with all clean files must exit 0 and check every file.
    let check_clean = Command::new(tona_fmt_bin())
        .arg("--check")
        .arg(&good1_vs)
        .arg(&good2_vs)
        .output()
        .expect("invoke tona-fmt --check good1.tona good2.tona");
    assert!(
        check_clean.status.success(),
        "`tona-fmt --check good1.tona good2.tona` must exit 0, stderr: {}",
        String::from_utf8_lossy(&check_clean.stderr)
    );
    let clean_stdout = String::from_utf8_lossy(&check_clean.stdout);
    assert!(clean_stdout.contains("good1.tona") && clean_stdout.contains("good2.tona"));

    // Multi-file in-place formatting must format ALL positional files, not only the last.
    let bad2_vs = dir.path().join("bad2.tona");
    fs::write(&bad2_vs, unformatted).expect("write bad2.tona");

    let fmt_both = Command::new(tona_fmt_bin())
        .arg(&bad_vs)
        .arg(&bad2_vs)
        .output()
        .expect("invoke tona-fmt bad.tona bad2.tona");
    assert!(
        fmt_both.status.success(),
        "`tona-fmt bad.tona bad2.tona` must exit 0, stderr: {}",
        String::from_utf8_lossy(&fmt_both.stderr)
    );
    assert_eq!(
        fs::read_to_string(&bad_vs).expect("read bad.tona"),
        canonical
    );
    assert_eq!(
        fs::read_to_string(&bad2_vs).expect("read bad2.tona"),
        canonical
    );

    // `--` must allow filenames beginning with `-` to be checked as positional paths.
    let dash_file = dir.path().join("-dash_name.tona");
    fs::write(&dash_file, canonical).expect("write -dash_name.tona");
    let check_dash = Command::new(tona_fmt_bin())
        .current_dir(dir.path())
        .args(["--check", "--", "-dash_name.tona"])
        .output()
        .expect("invoke tona-fmt --check -- -dash_name.tona");
    assert!(
        check_dash.status.success(),
        "`--` must treat `-dash_name.tona` as a file path, stderr: {}",
        String::from_utf8_lossy(&check_dash.stderr)
    );
}

/// Windows checkouts (`core.autocrlf=true`) carry `CRLF` sources: in-place formatting must agree
/// with `--check` (leave a canonical file byte-identical) and keep the file's line endings when
/// it does rewrite.
#[test]
fn test_tona_fmt_in_place_format_agrees_with_check_and_preserves_crlf_line_endings() {
    const CANONICAL_BPM_LINE: &str = "bpm: 120";
    const MESSY_BPM_LINE: &str = "bpm:      120";

    let canonical_lf = tona_fmt(
        r#"bpm: 120

kick = Drum(#kick)

#a 1bar {
    kick [X _ _ _]
}
"#,
    );
    assert_eq!(
        tona_fmt(&canonical_lf),
        canonical_lf,
        "fixture must be canonical"
    );
    assert!(canonical_lf.contains(CANONICAL_BPM_LINE));
    let canonical_crlf = canonical_lf.replace('\n', "\r\n");
    let messy_lf = canonical_lf.replace(CANONICAL_BPM_LINE, MESSY_BPM_LINE);
    assert_eq!(
        tona_fmt(&messy_lf),
        canonical_lf,
        "messy fixture must format to canonical"
    );
    let messy_crlf = messy_lf.replace('\n', "\r\n");

    let scratch = TempTargetDir::new("crlf");
    let canonical_path = scratch.path().join("canonical_crlf.tona");
    let messy_path = scratch.path().join("messy_crlf.tona");
    fs::write(&canonical_path, &canonical_crlf).expect("write canonical CRLF fixture");
    fs::write(&messy_path, &messy_crlf).expect("write messy CRLF fixture");

    let check = Command::new(tona_fmt_bin())
        .arg("--check")
        .arg(&canonical_path)
        .output()
        .expect("run tona-fmt --check");
    assert!(
        check.status.success(),
        "--check must accept a canonical CRLF file"
    );

    let format = Command::new(tona_fmt_bin())
        .arg(&canonical_path)
        .arg(&messy_path)
        .output()
        .expect("run tona-fmt in place");
    assert!(
        format.status.success(),
        "in-place format must succeed: {}",
        String::from_utf8_lossy(&format.stderr)
    );

    assert_eq!(
        fs::read(&canonical_path).expect("read canonical file"),
        canonical_crlf.as_bytes(),
        "a file that --check accepts must stay byte-identical after in-place formatting"
    );
    assert_eq!(
        fs::read(&messy_path).expect("read formatted file"),
        canonical_crlf.as_bytes(),
        "rewriting a CRLF file must keep CRLF line endings"
    );
}

#[test]
fn test_m24_4_builtin_presets_brand_free_concise_and_id_preserved() {
    let presets = builtin_presets();
    let via_get = get_presets();
    assert_eq!(presets.len(), 14, "expected exactly 14 built-in presets");
    assert_eq!(presets.len(), via_get.len());

    let expected_ids = [
        "neon_arcade_1994_vaporwave",
        "concrete_monolith",
        "apex_techno",
        "neon_horizon",
        "ambient_lydian_drift",
        "polyrhythmic_acid_303",
        "euclidean_techno_generator",
        "microtonal_19edo_chillhop",
        "cyberpunk_synthwave_arp",
        "titan_protocol",
        "pocket_sequencer_cyber_jam",
        "pocket_sampler_hiphop_groove",
        "punch_in_circus",
        "midnight_cellar_nu_jazz",
    ];
    let actual_ids: Vec<&str> = presets.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(
        actual_ids, expected_ids,
        "all 14 preset id slugs must be preserved"
    );

    let banned_brands = [
        "berghain",
        "village vanguard",
        "tb-303",
        "303",
        "tr-909",
        "909",
        "tr-808",
        "808",
        "moog",
        "juno",
        "prophet",
        "mpc",
        "sp-1200",
        "dx7",
        "rhodes",
        "wurlitzer",
        "ableton",
        "serum",
        "op-xy",
        "op-1",
        "ep-133",
        "k.o. ii",
        "ko-ii",
        "teenage engineering",
    ];

    let banned_title_clutter = [
        "(Full Song)",
        "(Full Modular Track)",
        "(Peak-Time Banger)",
        "(Master Edition)",
    ];

    for preset in &presets {
        assert_eq!(preset.title(), preset.name.as_str());
        assert_ne!(preset.name.trim(), "");
        assert_ne!(preset.description.trim(), "");

        for clutter in banned_title_clutter {
            assert!(
                !preset.name.contains(clutter),
                "preset '{}' title '{}' must not contain redundant clutter '{clutter}'",
                preset.id,
                preset.name
            );
        }

        let name_low = preset.name.to_ascii_lowercase();
        let cat_low = preset.category.to_ascii_lowercase();
        let desc_low = preset.description.to_ascii_lowercase();
        for brand in banned_brands {
            assert!(
                !name_low.contains(brand),
                "preset '{}' title '{}' must not contain brand/trademark '{brand}'",
                preset.id,
                preset.name
            );
            assert!(
                !cat_low.contains(brand),
                "preset '{}' category '{}' must not contain brand/trademark '{brand}'",
                preset.id,
                preset.category
            );
            assert!(
                !desc_low.contains(brand),
                "preset '{}' description '{}' must not contain brand/trademark '{brand}'",
                preset.id,
                preset.description
            );
        }

        assert!(
            !has_leading_bpm_prefix(&preset.description),
            "preset '{}' description '{}' must not start with a redundant `<N> BPM` prefix",
            preset.id,
            preset.description
        );
        assert!(
            preset.description.chars().count() <= 82 && !preset.description.contains('\n'),
            "preset '{}' description ({} chars) must be a concise <= 82-char single line without ellipsis truncation: '{}'",
            preset.id,
            preset.description.chars().count(),
            preset.description
        );

        let compiled = compile(&preset.code);
        assert!(
            compiled.diagnostics.is_empty() && compiled.graph.is_some(),
            "preset '{}' must compile with zero diagnostics, got: {:?}",
            preset.id,
            compiled.diagnostics
        );
    }
}
