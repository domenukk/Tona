//! Regression guard for M26.2 Rust toolchain target unification and bounded
//! multi-core `Justfile` / `package.json` configuration.

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

const TOOLCHAIN_FILENAME: &str = "rust-toolchain.toml";
const JUSTFILE_FILENAME: &str = "Justfile";
const PACKAGE_JSON_FILENAME: &str = "package.json";

const EXPECTED_CHANNEL: &str = "stable";
const TARGET_WASM32: &str = "wasm32-unknown-unknown";
const TARGET_THUMB_ARM: &str = "thumbv7em-none-eabihf";

const WASM_NIGHTLY_VAR_DECL: &str =
    "wasm_nightly := env_var_or_default(\"TONA_NIGHTLY_TOOLCHAIN\", \"nightly\")";
const NIGHTLY_BUILD_STD_PREFIX: &str =
    "cargo +{{ wasm_nightly }} build -Z build-std=panic_abort,std";
const BARE_BUILD_STD_PREFIX: &str = "cargo build -Z build-std";
const STABLE_CARGO_FLAG: &str = "+stable";
const CHECK_ARM_COMMAND: &str =
    "cargo check --lib --target thumbv7em-none-eabihf --no-default-features";
const BOUNDED_WORKSPACE_TEST_FLAGS: &str = "-j 4 -- --test-threads=2";
const BOUNDED_TEST_THREADS_FLAG: &str = "-- --test-threads=2";
const BOUNDED_JOBS_TOKEN: &str = "-j 4";
const BOUNDED_THREADS_TOKEN: &str = "--test-threads=2";
const SINGLE_THREADED_TEST_FLAG: &str = "--test-threads=1";
const SINGLE_JOB_CARGO_FLAG: &str = " -j 1 ";
const GETRANDOM_WASM_JS_CFG: &str = "--cfg getrandom_backend=\"wasm_js\"";
const WASM_GZIP_REFRESH_CMD: &str = "gzip -9 -k -f ./out/tonarack_bg.wasm ./out/tonarack.js";
const WASM_DEV_STALE_GZ_CLEAR_CMD: &str = "rm -f ./out/tonarack_bg.wasm.gz ./out/tonarack.js.gz";
const PLAYWRIGHT_WASM_SPEC_PATH: &str = "e2e/tonarack_and_tona_browser_screenshots.spec.ts";
const PLAYWRIGHT_WASM_HEADLESS_CMD: &str =
    "npx playwright test e2e/tonarack_and_tona_browser_screenshots.spec.ts --workers=1";
const BOUNDED_WORKSPACE_CLIPPY_CMD: &str =
    "cargo clippy --workspace --all-targets --all-features -j 4 -- -D warnings";
const CARGO_CLIPPY_PREFIX: &str = "cargo clippy";
const CARGO_TEST_PREFIX: &str = "cargo test";
const CARGO_BUILD_PREFIX: &str = "cargo +{{ wasm_nightly }} build";
const BOUNDED_CLIPPY_JOBS_FLAG: &str = " -j 4 ";
const LINT_RECIPE_HEADER: &str = "lint:";
const LINT_HYGIENE_CMD: &str = "python3 -B scripts/lint_hygiene.py";
const SCRIPTS_DIR_PREFIX: &str = "scripts/";
const EXPECTED_NIGHTLY_BUILD_STD_COUNT: usize = 4;
const EXPECTED_DEV_WASM_RECIPE_COUNT: usize = 3;
const EXPECTED_RELEASE_WASM_GZIP_COUNT: usize = 1;
const EXPECTED_BOUNDED_WORKSPACE_TEST_COUNT: usize = 1;
const STD_FEATURE_SCOPED_TEST_CMD: &str = "cargo test -p tonband -p tonalang --features std";
const EXPECTED_BOUNDED_WORKSPACE_CLIPPY_COUNT: usize = 2;
const MIN_EXPECTED_CARGO_TEST_LINES: usize = 11;

#[must_use]
fn workspace_root() -> PathBuf {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("crates/tonband must sit two levels below the workspace root")
        .to_path_buf()
}

#[must_use]
fn read_workspace_file(relative_name: &str) -> String {
    let path = workspace_root().join(relative_name);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()))
}

#[must_use]
fn parse_toml_string_assignment<'a>(contents: &'a str, key: &str) -> Option<&'a str> {
    for raw_line in contents.lines() {
        let line = raw_line
            .split('#')
            .next()
            .expect("split yields first item")
            .trim();
        let Some((lhs, rhs)) = line.split_once('=') else {
            continue;
        };
        if lhs.trim() == key {
            let trimmed = rhs.trim();
            return trimmed.strip_prefix('"').and_then(|s| s.strip_suffix('"'));
        }
    }
    None
}

#[must_use]
fn parse_toml_string_array<'a>(contents: &'a str, key: &str) -> Vec<&'a str> {
    for raw_line in contents.lines() {
        let line = raw_line
            .split('#')
            .next()
            .expect("split yields first item")
            .trim();
        let Some((lhs, rhs)) = line.split_once('=') else {
            continue;
        };
        if lhs.trim() == key {
            let trimmed = rhs.trim();
            let Some(inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
                continue;
            };
            return inner
                .split(',')
                .filter_map(|item| {
                    item.trim()
                        .strip_prefix('"')
                        .and_then(|s| s.strip_suffix('"'))
                })
                .collect();
        }
    }
    Vec::new()
}

#[must_use]
fn extract_justfile_script_paths(contents: &str) -> Vec<&str> {
    let mut paths = Vec::new();
    for raw_line in contents.lines() {
        let code = raw_line.split('#').next().expect("split yields first item");
        for (start, _) in code.match_indices(SCRIPTS_DIR_PREFIX) {
            let tail = &code[start..];
            let end = tail
                .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '.')))
                .unwrap_or(tail.len());
            let candidate = &tail[..end];
            if candidate.len() > SCRIPTS_DIR_PREFIX.len() && !paths.contains(&candidate) {
                paths.push(candidate);
            }
        }
    }
    paths
}

#[must_use]
fn extract_justfile_recipe_block(contents: &str, recipe_header: &str) -> String {
    let mut in_recipe = false;
    let mut block = String::new();
    for raw_line in contents.lines() {
        let trimmed = raw_line.trim();
        if !in_recipe {
            if !raw_line.starts_with(char::is_whitespace) && trimmed.starts_with(recipe_header) {
                in_recipe = true;
                block.push_str(raw_line);
                block.push('\n');
            }
            continue;
        }
        if raw_line.is_empty() {
            continue;
        }
        if raw_line.starts_with(' ') || raw_line.starts_with('\t') {
            block.push_str(raw_line);
            block.push('\n');
        } else {
            break;
        }
    }
    block
}

#[test]
fn rust_toolchain_toml_unifies_stable_with_wasm_and_arm_targets() {
    let contents = read_workspace_file(TOOLCHAIN_FILENAME);
    let channel = parse_toml_string_assignment(&contents, "channel");
    assert_eq!(
        channel,
        Some(EXPECTED_CHANNEL),
        "{TOOLCHAIN_FILENAME} must pin `channel = \"{EXPECTED_CHANNEL}\"`"
    );

    let targets = parse_toml_string_array(&contents, "targets");
    assert!(
        targets.contains(&TARGET_WASM32),
        "{TOOLCHAIN_FILENAME} `targets` must include `{TARGET_WASM32}`, got {targets:?}"
    );
    assert!(
        targets.contains(&TARGET_THUMB_ARM),
        "{TOOLCHAIN_FILENAME} `targets` must include `{TARGET_THUMB_ARM}`, got {targets:?}"
    );
}

#[test]
fn justfile_scopes_nightly_to_build_std_and_uses_bounded_multicore_tests() {
    let contents = read_workspace_file(JUSTFILE_FILENAME);

    assert!(
        contents.contains(WASM_NIGHTLY_VAR_DECL),
        "{JUSTFILE_FILENAME} must define `{WASM_NIGHTLY_VAR_DECL}`"
    );
    assert!(
        !contents.contains(BARE_BUILD_STD_PREFIX),
        "{JUSTFILE_FILENAME} must not invoke `{BARE_BUILD_STD_PREFIX}` without `+nightly`"
    );
    let nightly_build_std_hits = contents.matches(NIGHTLY_BUILD_STD_PREFIX).count();
    assert_eq!(
        nightly_build_std_hits, EXPECTED_NIGHTLY_BUILD_STD_COUNT,
        "{JUSTFILE_FILENAME} must invoke `{NIGHTLY_BUILD_STD_PREFIX}` in all {EXPECTED_NIGHTLY_BUILD_STD_COUNT} Bevy WASM recipes"
    );

    assert!(
        !contents.contains(STABLE_CARGO_FLAG),
        "{JUSTFILE_FILENAME} must not use `{STABLE_CARGO_FLAG}` workarounds now that {TOOLCHAIN_FILENAME} is stable"
    );
    assert!(
        contents.contains(CHECK_ARM_COMMAND),
        "{JUSTFILE_FILENAME} `check-arm` must invoke `{CHECK_ARM_COMMAND}`"
    );

    assert!(
        !contents.contains(SINGLE_THREADED_TEST_FLAG),
        "{JUSTFILE_FILENAME} must not force `{SINGLE_THREADED_TEST_FLAG}`"
    );
    assert!(
        !contents.contains(SINGLE_JOB_CARGO_FLAG),
        "{JUSTFILE_FILENAME} must not force `{SINGLE_JOB_CARGO_FLAG}`"
    );

    let workspace_bounded_hits = contents
        .lines()
        .filter(|line| {
            line.contains("cargo test --workspace") && line.contains(BOUNDED_WORKSPACE_TEST_FLAGS)
        })
        .count();
    assert_eq!(
        workspace_bounded_hits, EXPECTED_BOUNDED_WORKSPACE_TEST_COUNT,
        "{JUSTFILE_FILENAME} `test-all` must pass `{BOUNDED_WORKSPACE_TEST_FLAGS}` to the workspace test run"
    );
    let std_scoped_bounded_hits = contents
        .lines()
        .filter(|line| {
            line.contains(STD_FEATURE_SCOPED_TEST_CMD)
                && line.contains(BOUNDED_WORKSPACE_TEST_FLAGS)
        })
        .count();
    assert_eq!(
        std_scoped_bounded_hits, 1,
        "{JUSTFILE_FILENAME} `test-all` must scope `--features std` to `{STD_FEATURE_SCOPED_TEST_CMD}` with `{BOUNDED_WORKSPACE_TEST_FLAGS}`"
    );
    assert!(
        contents.contains(&format!(
            "cargo test --test presets {BOUNDED_JOBS_TOKEN} {BOUNDED_TEST_THREADS_FLAG}"
        )),
        "{JUSTFILE_FILENAME} `test-all` presets run must pass `{BOUNDED_JOBS_TOKEN} {BOUNDED_TEST_THREADS_FLAG}`"
    );
}

#[test]
fn justfile_lint_runs_hygiene_and_secondary_recipes_bound_jobs_and_test_threads() {
    let contents = read_workspace_file(JUSTFILE_FILENAME);
    let lint_block = extract_justfile_recipe_block(&contents, LINT_RECIPE_HEADER);
    assert!(
        lint_block.contains(LINT_HYGIENE_CMD),
        "{JUSTFILE_FILENAME} `{LINT_RECIPE_HEADER}` recipe must invoke `{LINT_HYGIENE_CMD}`, got:\n{lint_block}"
    );

    let mut cargo_test_count = 0usize;
    for (line_idx, raw_line) in contents.lines().enumerate() {
        let code = raw_line.split('#').next().expect("split yields first item");
        if code.contains(CARGO_BUILD_PREFIX) {
            assert!(
                code.contains(BOUNDED_JOBS_TOKEN),
                "{JUSTFILE_FILENAME}:{} `{CARGO_BUILD_PREFIX}` must bound compiler jobs with `{BOUNDED_JOBS_TOKEN}`: `{code}`",
                line_idx + 1
            );
        }
        if code.contains(CARGO_TEST_PREFIX) {
            cargo_test_count += 1;
            assert!(
                code.contains(BOUNDED_JOBS_TOKEN),
                "{JUSTFILE_FILENAME}:{} `{CARGO_TEST_PREFIX}` must bound compiler jobs with `{BOUNDED_JOBS_TOKEN}`: `{code}`",
                line_idx + 1
            );
            assert!(
                code.contains(BOUNDED_THREADS_TOKEN),
                "{JUSTFILE_FILENAME}:{} `{CARGO_TEST_PREFIX}` must bound test threads with `{BOUNDED_THREADS_TOKEN}`: `{code}`",
                line_idx + 1
            );
        }
    }
    assert!(
        cargo_test_count >= MIN_EXPECTED_CARGO_TEST_LINES,
        "Expected at least {MIN_EXPECTED_CARGO_TEST_LINES} `cargo test` invocations in {JUSTFILE_FILENAME}, found {cargo_test_count}"
    );
}

#[test]
fn justfile_enforces_bounded_clippy_wasm_flags_and_existing_script_targets() {
    let root = workspace_root();
    let contents = read_workspace_file(JUSTFILE_FILENAME);

    assert!(
        contents.contains(GETRANDOM_WASM_JS_CFG),
        "{JUSTFILE_FILENAME} `wasm_rustflags` must include `{GETRANDOM_WASM_JS_CFG}`"
    );

    let gzip_hits = contents.matches(WASM_GZIP_REFRESH_CMD).count();
    assert_eq!(
        gzip_hits, EXPECTED_RELEASE_WASM_GZIP_COUNT,
        "{JUSTFILE_FILENAME} must refresh `.gz` bundles via `{WASM_GZIP_REFRESH_CMD}` in `wasm-build-release`"
    );
    let stale_gz_clears = contents.matches(WASM_DEV_STALE_GZ_CLEAR_CMD).count();
    assert_eq!(
        stale_gz_clears, EXPECTED_DEV_WASM_RECIPE_COUNT,
        "{JUSTFILE_FILENAME} must clear stale `.gz` sidecars via `{WASM_DEV_STALE_GZ_CLEAR_CMD}` in all {EXPECTED_DEV_WASM_RECIPE_COUNT} dev WASM recipes"
    );

    assert!(
        contents.contains(PLAYWRIGHT_WASM_HEADLESS_CMD),
        "{JUSTFILE_FILENAME} `test-wasm-headless` must invoke `{PLAYWRIGHT_WASM_HEADLESS_CMD}`"
    );
    assert!(
        root.join(PLAYWRIGHT_WASM_SPEC_PATH).is_file(),
        "Playwright WASM spec `{PLAYWRIGHT_WASM_SPEC_PATH}` referenced by {JUSTFILE_FILENAME} must exist"
    );

    let workspace_clippy_hits = contents.matches(BOUNDED_WORKSPACE_CLIPPY_CMD).count();
    assert_eq!(
        workspace_clippy_hits, EXPECTED_BOUNDED_WORKSPACE_CLIPPY_COUNT,
        "{JUSTFILE_FILENAME} must invoke `{BOUNDED_WORKSPACE_CLIPPY_CMD}` in both `lint-clippy` and `test-all`"
    );
    for (line_idx, raw_line) in contents.lines().enumerate() {
        let code = raw_line.split('#').next().expect("split yields first item");
        if code.contains(CARGO_CLIPPY_PREFIX) {
            assert!(
                code.contains(BOUNDED_CLIPPY_JOBS_FLAG),
                "{JUSTFILE_FILENAME}:{} `cargo clippy` must bound compiler jobs with `{BOUNDED_CLIPPY_JOBS_FLAG}`: `{code}`",
                line_idx + 1
            );
        }
    }

    let script_paths = extract_justfile_script_paths(&contents);
    assert_ne!(
        script_paths.len(),
        0,
        "{JUSTFILE_FILENAME} should reference helper scripts under `{SCRIPTS_DIR_PREFIX}`"
    );
    for script_rel in script_paths {
        let full_path = root.join(script_rel);
        assert!(
            full_path.is_file(),
            "{JUSTFILE_FILENAME} references nonexistent script `{script_rel}` ({})",
            full_path.display()
        );
    }
}

#[derive(serde::Deserialize)]
struct PackageJsonManifest {
    scripts: std::collections::BTreeMap<String, String>,
}

const BUILD_WASM_SCRIPT_REL: &str = "scripts/build_wasm.ts";

#[test]
fn package_json_wasm_build_uses_unified_toolchain_without_plus_stable() {
    let package_json_text = read_workspace_file(PACKAGE_JSON_FILENAME);
    let parsed: PackageJsonManifest = serde_json::from_str(&package_json_text)
        .unwrap_or_else(|err| panic!("failed to parse {PACKAGE_JSON_FILENAME}: {err}"));
    let build_wasm = parsed
        .scripts
        .get("build:wasm")
        .expect("package.json must define scripts.build:wasm");

    assert!(
        !build_wasm.contains(STABLE_CARGO_FLAG) && !build_wasm.contains("cargo +nightly"),
        "{PACKAGE_JSON_FILENAME} `scripts.build:wasm` must not contain `{STABLE_CARGO_FLAG}` or `cargo +nightly`"
    );
    assert!(
        build_wasm.contains(BUILD_WASM_SCRIPT_REL) && build_wasm.contains("--mode release"),
        "{PACKAGE_JSON_FILENAME} `scripts.build:wasm` must delegate to `{BUILD_WASM_SCRIPT_REL} --mode release`"
    );

    let builder_src = read_workspace_file(BUILD_WASM_SCRIPT_REL);
    assert!(
        !builder_src.contains(STABLE_CARGO_FLAG) && !builder_src.contains("+nightly"),
        "{BUILD_WASM_SCRIPT_REL} must use the unified stable toolchain without `{STABLE_CARGO_FLAG}` or `+nightly`"
    );
    for required in [
        "const CARGO_BIN = \"cargo\"",
        "\"wasm32-unknown-unknown\"",
        "\"tonband-wasm\"",
        "\"tona-studio-wasm\"",
        "CARGO_ENCODED_RUSTFLAGS",
    ] {
        assert!(
            builder_src.contains(required),
            "{BUILD_WASM_SCRIPT_REL} missing expected unified build token `{required}`"
        );
    }
}
