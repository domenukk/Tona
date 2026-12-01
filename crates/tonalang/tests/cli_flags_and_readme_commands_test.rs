//! Integration tests verifying root `README.md` example paths and `tona-server` / `tona-render` CLI flags.

#![cfg(feature = "server")]

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root above crates/tonalang")
        .to_path_buf()
}

fn extract_example_vs_paths(markdown: &str) -> Vec<String> {
    let mut found = Vec::new();
    for token in markdown.split(|c: char| {
        c.is_whitespace() || matches!(c, '`' | '"' | '\'' | '(' | ')' | '[' | ']' | ',')
    }) {
        let trimmed = token.trim_start_matches("./");
        if trimmed.starts_with("examples/")
            && Path::new(trimmed)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("tona"))
            && !trimmed.contains('*')
            && !found.iter().any(|existing| existing == trimmed)
        {
            found.push(trimmed.to_string());
        }
    }
    found
}

#[test]
fn root_readme_example_vs_paths_exist_and_listen_flag_has_dir_argument() {
    let root = repo_root();
    let readme_path = root.join("README.md");
    let readme = fs::read_to_string(&readme_path).expect("read root README.md");

    let example_paths = extract_example_vs_paths(&readme);
    assert!(
        !example_paths.is_empty(),
        "root README.md should reference at least one examples/*.tona file"
    );
    for rel in &example_paths {
        let full = root.join(rel);
        assert!(
            full.is_file(),
            "root README.md references missing Tona example `{rel}` (resolved: {})",
            full.display()
        );
    }

    for (line_idx, line) in readme.lines().enumerate() {
        if let Some(pos) = line.find("--listen") {
            let after = line[pos + "--listen".len()..].trim();
            assert!(
                !after.is_empty() && !after.starts_with('-'),
                "README.md:{} passes `--listen` without a directory argument: `{line}`",
                line_idx + 1
            );
        }
    }
}

#[test]
fn tona_server_version_and_help_flags_exit_zero() {
    let server_bin = env!("CARGO_BIN_EXE_tona-server");
    let pkg_version = env!("CARGO_PKG_VERSION");

    for flag in ["-V", "--version"] {
        let out = Command::new(server_bin)
            .arg(flag)
            .output()
            .expect("run tona-server version flag");
        assert!(
            out.status.success(),
            "tona-server {flag} failed with {:?}; stderr={}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            stdout.contains("tona-server") && stdout.contains(pkg_version),
            "tona-server {flag} output missing version `{pkg_version}`: {stdout:?}"
        );
    }

    // `-h` must always print help and exit 0, even when followed by another token.
    for args in [vec!["-h"], vec!["--help"], vec!["-h", "127.0.0.1"]] {
        let out = Command::new(server_bin)
            .args(&args)
            .output()
            .expect("run tona-server help flag");
        assert!(
            out.status.success(),
            "tona-server {args:?} failed with {:?}; stderr={}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            stdout.contains("Usage: tona-server")
                && stdout.contains("-H, --host <HOST>")
                && stdout.contains("-V, --version"),
            "tona-server {args:?} missing expected usage text: {stdout}"
        );
    }
}

#[test]
fn tona_server_unknown_option_and_missing_values_exit_nonzero_with_stderr_diagnostic() {
    let server_bin = env!("CARGO_BIN_EXE_tona-server");

    let unknown = Command::new(server_bin)
        .arg("--unknown-flag")
        .output()
        .expect("run tona-server --unknown-flag");
    assert!(
        !unknown.status.success(),
        "tona-server --unknown-flag must exit non-zero"
    );
    let unknown_stderr = String::from_utf8_lossy(&unknown.stderr);
    assert!(
        unknown_stderr.contains("Error: unknown option '--unknown-flag'")
            && unknown_stderr.contains("Usage: tona-server"),
        "unexpected stderr for --unknown-flag: {unknown_stderr}"
    );

    for missing_args in [
        vec!["--port"],
        vec!["-p"],
        vec!["--host"],
        vec!["-H"],
        vec!["--static-dir"],
        vec!["--storage-dir"],
        vec!["--port", "--host", "127.0.0.1"],
    ] {
        let out = Command::new(server_bin)
            .args(&missing_args)
            .output()
            .expect("run tona-server with missing flag value");
        assert!(
            !out.status.success(),
            "tona-server {missing_args:?} must exit non-zero"
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("Error: missing value for"),
            "tona-server {missing_args:?} must report missing value on stderr, got: {stderr}"
        );
    }
}

#[test]
fn tona_render_uppercase_and_lowercase_version_flags_exit_zero() {
    let render_bin = env!("CARGO_BIN_EXE_tona-render");
    let pkg_version = env!("CARGO_PKG_VERSION");

    for flag in ["-V", "-v", "--version"] {
        let out = Command::new(render_bin)
            .arg(flag)
            .output()
            .expect("run tona-render version flag");
        assert!(
            out.status.success(),
            "tona-render {flag} failed with {:?}; stderr={}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            stdout.contains("tona-render") && stdout.contains(pkg_version),
            "tona-render {flag} output missing version `{pkg_version}`: {stdout:?}"
        );
    }

    let help_out = Command::new(render_bin)
        .arg("--help")
        .output()
        .expect("run tona-render --help");
    assert!(help_out.status.success());
    let help_stdout = String::from_utf8_lossy(&help_out.stdout);
    assert!(
        help_stdout.contains("-V, --version"),
        "tona-render --help should document `-V, --version`, got:\n{help_stdout}"
    );
}
