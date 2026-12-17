//! Release-hygiene integration test enforcing dual `MIT OR Apache-2.0` licensing,
//! presence of `README.md` across all 28 first-party crates and key directories,
//! zero broken relative Markdown links, and Node.js + Browser npm package metadata.

use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path, PathBuf},
};

use serde::Deserialize;

const EXPECTED_CRATE_COUNT: usize = 28;
const DUAL_LICENSE_SPDX: &str = "MIT OR Apache-2.0";
const EXPECTED_README_FILE: &str = "README.md";
const EXPECTED_REPOSITORY_URL: &str = "https://github.com/domenukk/tona";
const MAX_CRATES_IO_KEYWORDS: usize = 5;
const MAX_CRATES_IO_KEYWORD_LEN: usize = 20;
const MAX_CRATES_IO_CATEGORIES: usize = 5;
const EXPECTED_NPM_PACKAGE_NAME: &str = "tonband";
const EXPECTED_NPM_GIT_REPO_URL: &str = "git+https://github.com/domenukk/Tona.git";
const EXPECTED_NPM_REPO_DIRECTORY: &str = "crates/tonband-wasm";
const EXPECTED_NODE_MJS_EXPORT: &str = "./tonband_wasm.node.mjs";
const EXPECTED_NODE_DMTS_TYPES: &str = "./tonband_wasm.node.d.mts";
const EXPECTED_WEB_JS_EXPORT: &str = "./tonband_wasm.js";

const EXTRA_CHECKED_READMES: &[&str] = &[
    "README.md",
    "CHANGELOG.md",
    "RELEASING.md",
    "docs/README.md",
    "docs/tona_render.md",
    "docs/web_bundles.md",
    "docs/web_embedding.md",
    "examples/README.md",
    "examples/node_embedding/README.md",
    "examples/web_embedding/README.md",
    "examples/web_embedding/pkg/README.md",
    "tona/README.md",
    "e2e/README.md",
    "prompts/README.md",
    "skills/README.md",
    "THIRD_PARTY_NOTICES.md",
    "SECURITY.md",
];

const PACKAGE_JSON_REL: &str = "package.json";
const PACKAGE_LOCK_REL: &str = "package-lock.json";
const EXPECTED_NPM_LOCKFILE_VERSION: u32 = 3;
const EXPECTED_NPM_REGISTRY_PREFIX: &str = "https://registry.npmjs.org/";
const BANNED_LOCKFILE_SUBSTRINGS: &[&str] =
    &[".corp.", ".internal", "/usr/local/", "/home/", "/Users/"];
const FINALIZE_WASM_PKG_SCRIPT_REL: &str = "scripts/finalize_tonband_wasm_pkg.mjs";
const NODE_MJS_FILENAME: &str = "tonband_wasm.node.mjs";
const NODE_MJS_INTERPOLATED_EXPORT: &str = "./${NODE_MJS_FILENAME}";

#[derive(Debug, Deserialize)]
struct BasicPackageJson {
    license: Option<String>,
    #[serde(default, rename = "devDependencies")]
    dev_dependencies: BTreeMap<String, String>,
    #[serde(default)]
    dependencies: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
struct PackageLockEntry {
    #[serde(default)]
    resolved: Option<String>,
    #[serde(default, rename = "devDependencies")]
    dev_dependencies: BTreeMap<String, String>,
    #[serde(default)]
    dependencies: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
struct PackageLockJson {
    #[serde(rename = "lockfileVersion")]
    lockfile_version: u32,
    packages: BTreeMap<String, PackageLockEntry>,
}

#[derive(Debug, Deserialize)]
struct ExportConditionTarget {
    types: String,
    import: String,
    default: String,
}

#[derive(Debug, Deserialize)]
struct RootExportConditions {
    node: ExportConditionTarget,
    browser: ExportConditionTarget,
    types: String,
    import: String,
    default: String,
}

#[derive(Debug, Deserialize)]
struct WasmSdkExports {
    #[serde(rename = ".")]
    dot: RootExportConditions,
    #[serde(rename = "./worklet")]
    subpath_worklet: ExportConditionTarget,
    #[serde(rename = "./node")]
    subpath_node: ExportConditionTarget,
    #[serde(rename = "./browser")]
    subpath_browser: ExportConditionTarget,
    #[serde(rename = "./wasm")]
    wasm_subpath: String,
    #[serde(rename = "./tonband_wasm_bg.wasm")]
    wasm_binary: String,
    #[serde(rename = "./package.json")]
    package_json: String,
}

#[derive(Debug, Deserialize)]
struct NpmRepositoryMetadata {
    #[serde(rename = "type")]
    repo_type: String,
    url: String,
    directory: String,
}

#[derive(Debug, Deserialize)]
struct WasmSdkPackageJson {
    name: String,
    version: String,
    license: String,
    repository: NpmRepositoryMetadata,
    #[serde(rename = "type")]
    module_type: String,
    main: String,
    types: String,
    exports: WasmSdkExports,
    files: Vec<String>,
}

pub(crate) fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root above crates/tonalang")
        .to_path_buf()
}

fn normalize_relative_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                assert!(
                    normalized.pop(),
                    "Relative link escaped above repository root: {}",
                    path.display()
                );
            }
            Component::Normal(seg) => normalized.push(seg),
            Component::RootDir | Component::Prefix(_) => {
                panic!(
                    "Expected relative Markdown link, got absolute path: {}",
                    path.display()
                );
            }
        }
    }
    normalized
}

fn extract_markdown_link_targets(line: &str) -> Vec<String> {
    let mut links = Vec::new();
    let bytes = line.as_bytes();
    let mut idx = 0;
    while idx < bytes.len() {
        if bytes[idx] == b'`' {
            idx += 1;
            while idx < bytes.len() && bytes[idx] != b'`' {
                idx += 1;
            }
            idx += 1;
            continue;
        }
        if bytes[idx] == b'[' {
            let mut close_bracket = idx + 1;
            while close_bracket < bytes.len() && bytes[close_bracket] != b']' {
                close_bracket += 1;
            }
            if close_bracket + 1 < bytes.len() && bytes[close_bracket + 1] == b'(' {
                let start = close_bracket + 2;
                let mut close_paren = start;
                while close_paren < bytes.len() && bytes[close_paren] != b')' {
                    close_paren += 1;
                }
                if close_paren < bytes.len() {
                    let raw = line[start..close_paren].trim();
                    let without_anchor = raw.split('#').next().expect("split yields first item");
                    if !without_anchor.is_empty() && !without_anchor.starts_with("mailto:") {
                        links.push(without_anchor.to_string());
                    }
                    idx = close_paren + 1;
                    continue;
                }
            }
        }
        idx += 1;
    }
    links
}

#[derive(Debug, Default)]
struct ParsedPackageSection {
    has_own_workspace_table: bool,
    scalars: BTreeMap<String, String>,
    workspace_inherited: BTreeMap<String, bool>,
    pub(crate) arrays: BTreeMap<String, Vec<String>>,
}

fn strip_toml_line_comment(line: &str) -> &str {
    let mut in_quotes = false;
    let bytes = line.as_bytes();
    let mut idx = 0;
    while idx < bytes.len() {
        if bytes[idx] == b'"' && (idx == 0 || bytes[idx - 1] != b'\\') {
            in_quotes = !in_quotes;
        } else if bytes[idx] == b'#' && !in_quotes {
            return &line[..idx];
        }
        idx += 1;
    }
    line
}

fn parse_toml_string_array_items(raw_array: &str) -> Vec<String> {
    let inner = raw_array
        .trim()
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or_else(|| panic!("Expected bracketed TOML array, got: {raw_array}"));
    inner
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(|item| item.trim_matches('"').to_string())
        .collect()
}

pub(crate) fn parse_toml_table_section(
    cargo_toml: &str,
    target_header: &str,
) -> ParsedPackageSection {
    let mut parsed = ParsedPackageSection::default();
    let mut in_target = false;
    let mut pending_array_key: Option<String> = None;
    let mut pending_array_buf = String::new();

    for raw_line in cargo_toml.lines() {
        let trimmed = strip_toml_line_comment(raw_line).trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(key) = pending_array_key.take() {
            pending_array_buf.push(' ');
            pending_array_buf.push_str(trimmed);
            if trimmed.ends_with(']') {
                parsed
                    .arrays
                    .insert(key, parse_toml_string_array_items(&pending_array_buf));
                pending_array_buf.clear();
            } else {
                pending_array_key = Some(key);
            }
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if trimmed == "[workspace]" {
                parsed.has_own_workspace_table = true;
            }
            in_target = trimmed == target_header;
            continue;
        }
        if !in_target {
            continue;
        }
        if let Some((raw_k, raw_v)) = trimmed.split_once('=') {
            let key = raw_k.trim();
            let val = raw_v.trim();
            if let Some(base_key) = key.strip_suffix(".workspace") {
                parsed
                    .workspace_inherited
                    .insert(base_key.trim().to_string(), val == "true");
            } else if val.starts_with('{') && val.contains("workspace") && val.contains("true") {
                parsed.workspace_inherited.insert(key.to_string(), true);
            } else if val.starts_with('[') {
                if val.ends_with(']') {
                    parsed
                        .arrays
                        .insert(key.to_string(), parse_toml_string_array_items(val));
                } else {
                    pending_array_key = Some(key.to_string());
                    pending_array_buf.clear();
                    pending_array_buf.push_str(val);
                }
            } else {
                parsed
                    .scalars
                    .insert(key.to_string(), val.trim_matches('"').to_string());
            }
        }
    }
    assert!(
        pending_array_key.is_none(),
        "Unterminated array in {target_header}"
    );
    parsed
}

fn resolve_package_scalar<'a>(
    pkg: &'a ParsedPackageSection,
    workspace_pkg: &'a ParsedPackageSection,
    key: &str,
) -> Option<&'a str> {
    if pkg.workspace_inherited.get(key).copied() == Some(true) {
        workspace_pkg.scalars.get(key).map(String::as_str)
    } else {
        pkg.scalars.get(key).map(String::as_str)
    }
}

fn is_non_dev_dependency_section(header_inner: &str) -> bool {
    header_inner == "dependencies"
        || header_inner == "build-dependencies"
        || (header_inner.starts_with("target.")
            && (header_inner.ends_with(".dependencies")
                || header_inner.ends_with(".build-dependencies")))
}

const fn brace_delta_outside_quotes(text: &str) -> isize {
    let mut in_quotes = false;
    let mut delta = 0isize;
    let bytes = text.as_bytes();
    let mut idx = 0;
    while idx < bytes.len() {
        if bytes[idx] == b'"' && (idx == 0 || bytes[idx - 1] != b'\\') {
            in_quotes = !in_quotes;
        } else if !in_quotes {
            if bytes[idx] == b'{' {
                delta += 1;
            } else if bytes[idx] == b'}' {
                delta -= 1;
            }
        }
        idx += 1;
    }
    delta
}

fn parse_inline_toml_table_scalars(raw_table: &str) -> BTreeMap<String, String> {
    let inner = raw_table
        .trim()
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .unwrap_or_else(|| panic!("Expected inline TOML table, got: {raw_table}"));
    let mut map = BTreeMap::new();
    let mut in_quotes = false;
    let mut bracket_depth = 0usize;
    let mut entry_start = 0usize;
    let bytes = inner.as_bytes();

    for idx in 0..=bytes.len() {
        let at_end = idx == bytes.len();
        if !at_end {
            let b = bytes[idx];
            if b == b'"' && (idx == 0 || bytes[idx - 1] != b'\\') {
                in_quotes = !in_quotes;
                continue;
            }
            if in_quotes {
                continue;
            }
            if b == b'[' || b == b'{' {
                bracket_depth += 1;
                continue;
            }
            if b == b']' || b == b'}' {
                bracket_depth = bracket_depth.saturating_sub(1);
                continue;
            }
        }
        if at_end || (bracket_depth == 0 && bytes[idx] == b',') {
            let part = inner[entry_start..idx].trim();
            if let Some((k, v)) = part.split_once('=') {
                map.insert(k.trim().to_string(), v.trim().trim_matches('"').to_string());
            }
            entry_start = idx + 1;
        }
    }
    map
}

fn manifest_declares_lib_target(crate_dir: &Path, manifest_text: &str) -> bool {
    crate_dir.join("src/lib.rs").is_file()
        || manifest_text
            .lines()
            .any(|line| strip_toml_line_comment(line).trim() == "[lib]")
}

fn check_inline_dep_spec(manifest_rel: &str, dep_name: &str, raw_table: &str) {
    let fields = parse_inline_toml_table_scalars(raw_table);
    if let Some(path_val) = fields.get("path")
        && path_val.starts_with("../")
    {
        if let Some(pkg_name) = fields.get("package") {
            assert_ne!(
                pkg_name.trim(),
                "",
                "{manifest_rel} renamed path dependency `{dep_name}` must specify a non-empty `package` name"
            );
        }
        let version = fields.get("version").map_or("", String::as_str);
        assert_ne!(
            version.trim(),
            "",
            "{manifest_rel} non-dev path dependency `{dep_name}` (`path = \"{path_val}\"`) must specify `version`"
        );
    }
}

fn assert_non_dev_path_deps_specify_version(manifest_rel: &str, cargo_toml: &str) {
    let mut in_non_dev_deps = false;
    let mut pending_dep: Option<(String, String, isize)> = None;

    for raw_line in cargo_toml.lines() {
        let trimmed = strip_toml_line_comment(raw_line).trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some((dep_name, mut buf, mut depth)) = pending_dep.take() {
            buf.push(' ');
            buf.push_str(trimmed);
            depth += brace_delta_outside_quotes(trimmed);
            if depth <= 0 {
                check_inline_dep_spec(manifest_rel, &dep_name, &buf);
            } else {
                pending_dep = Some((dep_name, buf, depth));
            }
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            let header_inner = trimmed.trim_start_matches('[').trim_end_matches(']').trim();
            in_non_dev_deps =
                !trimmed.starts_with("[[") && is_non_dev_dependency_section(header_inner);
            continue;
        }
        if !in_non_dev_deps {
            continue;
        }
        if let Some((raw_k, raw_v)) = trimmed.split_once('=') {
            let dep_name = raw_k.trim();
            let val = raw_v.trim();
            if val.starts_with('{') {
                let depth = brace_delta_outside_quotes(val);
                if depth <= 0 {
                    check_inline_dep_spec(manifest_rel, dep_name, val);
                } else {
                    pending_dep = Some((dep_name.to_string(), val.to_string(), depth));
                }
            }
        }
    }
    assert!(
        pending_dep.is_none(),
        "Unterminated inline dependency table in {manifest_rel}"
    );
}

fn assert_readme_exists_and_links_resolve(
    root: &Path,
    readme_rel: &str,
    is_publishable_crate: bool,
) {
    let full_path = root.join(readme_rel);
    assert!(
        full_path.is_file(),
        "Expected README to exist on disk: {readme_rel} ({})",
        full_path.display()
    );
    let content = fs::read_to_string(&full_path)
        .unwrap_or_else(|err| panic!("Failed to read {readme_rel}: {err}"));
    assert_ne!(content.trim(), "", "README must not be empty: {readme_rel}");

    let parent_rel = Path::new(readme_rel)
        .parent()
        .unwrap_or_else(|| Path::new(""));
    let mut in_code_fence = false;
    for (line_idx, line) in content.lines().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_code_fence = !in_code_fence;
            continue;
        }
        if in_code_fence {
            continue;
        }
        for target in extract_markdown_link_targets(line) {
            if let Some(repo_rel) = target
                .strip_prefix("https://github.com/domenukk/tona/blob/main/")
                .or_else(|| {
                    target.strip_prefix("https://raw.githubusercontent.com/domenukk/tona/main/")
                })
            {
                let resolved_full = root.join(repo_rel);
                assert!(
                    resolved_full.exists(),
                    "{readme_rel}:{} has broken GitHub main link '{}' (missing: {})",
                    line_idx + 1,
                    target,
                    resolved_full.display()
                );
                continue;
            }
            if target.starts_with("http://") || target.starts_with("https://") {
                continue;
            }
            if is_publishable_crate {
                assert!(
                    !Path::new(&target)
                        .components()
                        .any(|c| matches!(c, Component::ParentDir)),
                    "{readme_rel}:{} in publishable crate uses `..` relative link '{}' (breaks crates.io & docs.rs)",
                    line_idx + 1,
                    target
                );
            }
            let resolved_rel = normalize_relative_path(&parent_rel.join(&target));
            let resolved_full = root.join(&resolved_rel);
            assert!(
                resolved_full.exists(),
                "{readme_rel}:{} has broken relative link '{}' (resolved: {})",
                line_idx + 1,
                target,
                resolved_full.display()
            );
        }
    }
}

#[test]
fn root_dual_license_files_exist_and_contain_canonical_terms() {
    let root = workspace_root();
    let license_notice = fs::read_to_string(root.join("LICENSE")).expect("read root LICENSE");
    let license_mit = fs::read_to_string(root.join("LICENSE-MIT")).expect("read LICENSE-MIT");
    let license_apache =
        fs::read_to_string(root.join("LICENSE-APACHE")).expect("read LICENSE-APACHE");

    assert!(
        license_notice.contains("LICENSE-APACHE") && license_notice.contains("LICENSE-MIT"),
        "Root LICENSE must reference both LICENSE-APACHE and LICENSE-MIT"
    );
    assert!(
        license_mit.contains("MIT License")
            && license_mit.contains("Copyright (c) 2024-2026 The Tona Authors")
            && license_mit.contains("Permission is hereby granted, free of charge"),
        "LICENSE-MIT missing expected MIT terms"
    );
    assert!(
        license_apache.contains("Apache License")
            && license_apache.contains("Version 2.0, January 2004")
            && license_apache.contains("http://www.apache.org/licenses/LICENSE-2.0"),
        "LICENSE-APACHE missing expected Apache-2.0 terms"
    );
}

#[test]
fn all_first_party_crates_declare_dual_license_and_valid_readmes() {
    let root = workspace_root();
    let root_manifest_text =
        fs::read_to_string(root.join("Cargo.toml")).expect("read root Cargo.toml");
    let workspace_pkg = parse_toml_table_section(&root_manifest_text, "[workspace.package]");
    assert_eq!(
        workspace_pkg.scalars.get("repository").map(String::as_str),
        Some(EXPECTED_REPOSITORY_URL),
        "Root Cargo.toml [workspace.package] must set `repository = \"{EXPECTED_REPOSITORY_URL}\"`"
    );

    let crates_dir = root.join("crates");
    let mut crate_dirs: Vec<PathBuf> = fs::read_dir(&crates_dir)
        .expect("read crates/ directory")
        .filter_map(|entry| {
            let p = entry.expect("dir entry").path();
            p.join("Cargo.toml").is_file().then_some(p)
        })
        .collect();
    crate_dirs.sort();

    assert_eq!(
        crate_dirs.len(),
        EXPECTED_CRATE_COUNT,
        "Expected {EXPECTED_CRATE_COUNT} first-party crates under crates/, found {}",
        crate_dirs.len()
    );

    for crate_dir in &crate_dirs {
        let crate_name = crate_dir
            .file_name()
            .and_then(|n| n.to_str())
            .expect("UTF-8 crate dir name");
        let manifest_rel = format!("crates/{crate_name}/Cargo.toml");
        let manifest_text = fs::read_to_string(crate_dir.join("Cargo.toml"))
            .unwrap_or_else(|err| panic!("Failed to read {manifest_rel}: {err}"));
        let pkg = parse_toml_table_section(&manifest_text, "[package]");

        if !pkg.has_own_workspace_table {
            assert_eq!(
                pkg.workspace_inherited.get("repository"),
                Some(&true),
                "{manifest_rel}"
            );
        }
        for (key, expected) in [
            ("repository", EXPECTED_REPOSITORY_URL),
            ("license", DUAL_LICENSE_SPDX),
            ("readme", EXPECTED_README_FILE),
        ] {
            assert_eq!(
                resolve_package_scalar(&pkg, &workspace_pkg, key),
                Some(expected),
                "{manifest_rel}:{key}"
            );
        }

        if pkg.scalars.get("publish").map(String::as_str) != Some("false") {
            const VALID_CATEGORY_SLUGS: &[&str] = &[
                "command-line-utilities",
                "compilers",
                "database-implementations",
                "development-tools::procedural-macro-helpers",
                "embedded",
                "encoding",
                "game-development",
                "graphics",
                "gui",
                "multimedia::audio",
                "multimedia::video",
                "no-std",
                "rendering",
                "wasm",
            ];
            let pkg_name = pkg
                .scalars
                .get("name")
                .unwrap_or_else(|| panic!("{manifest_rel} missing `name`"));
            assert_eq!(
                resolve_package_scalar(&pkg, &workspace_pkg, "edition"),
                Some("2024"),
                "{manifest_rel}:edition"
            );
            let rust_ver = resolve_package_scalar(&pkg, &workspace_pkg, "rust-version")
                .unwrap_or_else(|| panic!("{manifest_rel} must specify `rust-version`"));
            let ver_parts: Vec<u32> = rust_ver
                .split('.')
                .map(|seg| {
                    seg.parse::<u32>().unwrap_or_else(|err| {
                        panic!("{manifest_rel}: invalid `rust-version` `{rust_ver}`: {err}")
                    })
                })
                .collect();
            assert!(
                ver_parts.len() == 3 && (ver_parts[0], ver_parts[1]) >= (1, 89),
                "{manifest_rel}: `rust-version` `{rust_ver}` must be a 3-part semver >= 1.89.0"
            );
            let expected_docs_url = format!("https://docs.rs/{pkg_name}");
            assert_eq!(
                resolve_package_scalar(&pkg, &workspace_pkg, "documentation"),
                Some(expected_docs_url.as_str()),
                "{manifest_rel}:documentation"
            );
            let desc = resolve_package_scalar(&pkg, &workspace_pkg, "description")
                .unwrap_or_else(|| panic!("{manifest_rel} must specify `description`"));
            assert_ne!(
                desc.trim(),
                "",
                "{manifest_rel} `description` must not be empty"
            );
            let keywords = pkg
                .arrays
                .get("keywords")
                .unwrap_or_else(|| panic!("{manifest_rel} must specify `keywords`"));
            assert!(
                (1..=MAX_CRATES_IO_KEYWORDS).contains(&keywords.len()),
                "{manifest_rel}"
            );
            for kw in keywords {
                assert!(
                    (1..=MAX_CRATES_IO_KEYWORD_LEN).contains(&kw.len()),
                    "{manifest_rel}:{kw}"
                );
            }
            let categories = pkg
                .arrays
                .get("categories")
                .unwrap_or_else(|| panic!("{manifest_rel} must specify `categories`"));
            assert!(
                (1..=MAX_CRATES_IO_CATEGORIES).contains(&categories.len()),
                "{manifest_rel}"
            );
            for cat in categories {
                assert!(
                    VALID_CATEGORY_SLUGS.contains(&cat.as_str()),
                    "{manifest_rel} uses unknown crates.io category slug `{cat}`"
                );
            }
            let has_lib = manifest_declares_lib_target(crate_dir, &manifest_text);
            if has_lib {
                assert!(
                    manifest_text.contains("[package.metadata.docs.rs]"),
                    "{manifest_rel} publishable library crate must declare `[package.metadata.docs.rs]`"
                );
            } else {
                let readme_text = fs::read_to_string(crate_dir.join(EXPECTED_README_FILE))
                    .expect("read bin crate README.md");
                assert!(
                    !readme_text.contains(&format!("cargo add {pkg_name}")),
                    "{manifest_rel} binary-only crate README must not advertise `cargo add {pkg_name}`"
                );
            }
            assert_non_dev_path_deps_specify_version(&manifest_rel, &manifest_text);
            for lic in ["LICENSE-MIT", "LICENSE-APACHE"] {
                assert!(
                    crate_dir.join(lic).is_file(),
                    "{manifest_rel} missing `{lic}`"
                );
            }
        }

        let is_publishable = pkg.scalars.get("publish").map(String::as_str) != Some("false");
        let readme_rel = format!("crates/{crate_name}/{EXPECTED_README_FILE}");
        assert_readme_exists_and_links_resolve(&root, &readme_rel, is_publishable);
    }

    for extra_readme in EXTRA_CHECKED_READMES {
        if *extra_readme == "examples/web_embedding/pkg/README.md"
            && !root.join(extra_readme).exists()
        {
            continue;
        }
        assert_readme_exists_and_links_resolve(&root, extra_readme, false);
    }
}

fn assert_basic_package_json_dual_license(repo_root: &Path, rel: &str) -> BasicPackageJson {
    let raw = fs::read_to_string(repo_root.join(rel))
        .unwrap_or_else(|err| panic!("Failed to read {rel}: {err}"));
    let parsed: BasicPackageJson =
        serde_json::from_str(&raw).unwrap_or_else(|err| panic!("Invalid JSON in {rel}: {err}"));
    assert_eq!(
        parsed.license.as_deref(),
        Some(DUAL_LICENSE_SPDX),
        "{rel} must specify `\"license\": \"{DUAL_LICENSE_SPDX}\"`"
    );
    parsed
}

fn verify_package_lock_at_root(repo_root: &Path, root_pkg: &BasicPackageJson) {
    let lock_path = repo_root.join(PACKAGE_LOCK_REL);
    assert!(
        lock_path.is_file(),
        "{PACKAGE_LOCK_REL} must exist at repository root: {}",
        lock_path.display()
    );
    let lock_raw = fs::read_to_string(&lock_path)
        .unwrap_or_else(|err| panic!("Failed to read {PACKAGE_LOCK_REL}: {err}"));

    for banned in BANNED_LOCKFILE_SUBSTRINGS {
        assert!(
            !lock_raw.contains(banned),
            "{PACKAGE_LOCK_REL} must not contain internal proxy or workstation substring `{banned}`"
        );
    }
    if let Some(win_path) = confidentiality::find_windows_users_path(&lock_raw) {
        panic!("{PACKAGE_LOCK_REL} must not contain Windows workstation path `{win_path}`");
    }

    let lock_parsed: PackageLockJson = serde_json::from_str(&lock_raw)
        .unwrap_or_else(|err| panic!("Invalid JSON in {PACKAGE_LOCK_REL}: {err}"));
    assert_eq!(
        lock_parsed.lockfile_version, EXPECTED_NPM_LOCKFILE_VERSION,
        "{PACKAGE_LOCK_REL} must declare `\"lockfileVersion\": {EXPECTED_NPM_LOCKFILE_VERSION}`"
    );

    let root_entry = lock_parsed.packages.get("").unwrap_or_else(|| {
        panic!("{PACKAGE_LOCK_REL} `packages` map must contain root `\"\"` entry")
    });
    let lock_dev_keys: Vec<&String> = root_entry.dev_dependencies.keys().collect();
    let pkg_dev_keys: Vec<&String> = root_pkg.dev_dependencies.keys().collect();
    assert_eq!(
        lock_dev_keys, pkg_dev_keys,
        "{PACKAGE_LOCK_REL} root `devDependencies` keys {lock_dev_keys:?} must match {PACKAGE_JSON_REL} {pkg_dev_keys:?}"
    );
    assert_eq!(
        root_entry.dev_dependencies, root_pkg.dev_dependencies,
        "{PACKAGE_LOCK_REL} root `devDependencies` specs must match {PACKAGE_JSON_REL}"
    );
    assert_eq!(
        root_entry.dependencies, root_pkg.dependencies,
        "{PACKAGE_LOCK_REL} root `dependencies` specs must match {PACKAGE_JSON_REL}"
    );

    for (pkg_key, entry) in &lock_parsed.packages {
        if let Some(resolved) = entry.resolved.as_deref() {
            assert!(
                resolved.starts_with(EXPECTED_NPM_REGISTRY_PREFIX),
                "{PACKAGE_LOCK_REL} must not contain internal proxy or non-npmjs resolved URL in `{pkg_key}`: `{resolved}`"
            );
            if let Some(pkg_name) = pkg_key.rsplit("node_modules/").next()
                && !pkg_name.is_empty()
                && pkg_key.contains("node_modules/")
            {
                let tarball_stem = pkg_name.rsplit('/').next().unwrap_or(pkg_name);
                let expected_tarball_prefix =
                    format!("{EXPECTED_NPM_REGISTRY_PREFIX}{pkg_name}/-/{tarball_stem}-");
                assert!(
                    !resolved.contains("/-/@") && resolved.starts_with(&expected_tarball_prefix),
                    "{PACKAGE_LOCK_REL} has malformed scoped tarball URL in `{pkg_key}`: `{resolved}` (expected prefix `{expected_tarball_prefix}`)"
                );
            }
        }
    }

    for dep_name in root_pkg.dev_dependencies.keys() {
        let node_modules_key = format!("node_modules/{dep_name}");
        assert!(
            lock_parsed.packages.contains_key(&node_modules_key),
            "{PACKAGE_LOCK_REL} `packages` is missing resolved entry `{node_modules_key}` for devDependency `{dep_name}`"
        );
    }
}

const SDK_REQUIRED_FILES: &[&str] = &[
    "tonband_wasm_bg.wasm",
    "tonband_wasm_bg.wasm.d.ts",
    "tonband_wasm.js",
    "tonband_wasm.d.ts",
    "tonband_wasm.node.mjs",
    "tonband_wasm.node.d.mts",
    "worklet.mjs",
    "worklet.d.mts",
    "README.md",
    "LICENSE-MIT",
    "LICENSE-APACHE",
];

fn verify_wasm_sdk_pkg_dir(pkg_dir: &Path) {
    let raw = fs::read_to_string(pkg_dir.join("package.json")).expect("read SDK package.json");
    let pkg: WasmSdkPackageJson = serde_json::from_str(&raw).expect("parse SDK package.json");
    assert_ne!(pkg.version.trim(), "");
    let checks = [
        (&*pkg.name, EXPECTED_NPM_PACKAGE_NAME),
        (&*pkg.license, DUAL_LICENSE_SPDX),
        (&*pkg.repository.repo_type, "git"),
        (&*pkg.repository.url, EXPECTED_NPM_GIT_REPO_URL),
        (&*pkg.repository.directory, EXPECTED_NPM_REPO_DIRECTORY),
        (&*pkg.module_type, "module"),
        (&*pkg.main, EXPECTED_WEB_JS_EXPORT),
        (&*pkg.types, "./tonband_wasm.d.ts"),
        (&*pkg.exports.dot.node.types, EXPECTED_NODE_DMTS_TYPES),
        (&*pkg.exports.dot.node.import, EXPECTED_NODE_MJS_EXPORT),
        (&*pkg.exports.dot.node.default, EXPECTED_NODE_MJS_EXPORT),
        (&*pkg.exports.dot.browser.import, EXPECTED_WEB_JS_EXPORT),
        (&*pkg.exports.dot.import, EXPECTED_WEB_JS_EXPORT),
        (&*pkg.exports.dot.default, EXPECTED_WEB_JS_EXPORT),
        (&*pkg.exports.dot.types, "./tonband_wasm.d.ts"),
        (&*pkg.exports.subpath_worklet.types, "./worklet.d.mts"),
        (&*pkg.exports.subpath_worklet.import, "./worklet.mjs"),
        (&*pkg.exports.subpath_worklet.default, "./worklet.mjs"),
        (&*pkg.exports.subpath_node.import, EXPECTED_NODE_MJS_EXPORT),
        (&*pkg.exports.subpath_browser.import, EXPECTED_WEB_JS_EXPORT),
        (&*pkg.exports.wasm_subpath, "./tonband_wasm_bg.wasm"),
        (&*pkg.exports.wasm_binary, "./tonband_wasm_bg.wasm"),
        (&*pkg.exports.package_json, "./package.json"),
    ];
    for (actual, expected) in checks {
        assert_eq!(actual, expected);
    }
    for req in SDK_REQUIRED_FILES {
        assert!(
            pkg.files.iter().any(|f| f == req),
            "SDK files missing `{req}`"
        );
        assert!(pkg_dir.join(req).is_file(), "SDK file missing `{req}`");
    }
}

fn verify_npm_manifests_at_root(repo_root: &Path) {
    let root_pkg = assert_basic_package_json_dual_license(repo_root, PACKAGE_JSON_REL);
    verify_package_lock_at_root(repo_root, &root_pkg);

    let finalize_script_path = repo_root.join(FINALIZE_WASM_PKG_SCRIPT_REL);
    let finalize_script = fs::read_to_string(&finalize_script_path)
        .unwrap_or_else(|err| panic!("Failed to read {FINALIZE_WASM_PKG_SCRIPT_REL}: {err}"));
    assert!(
        finalize_script.contains(DUAL_LICENSE_SPDX),
        "{FINALIZE_WASM_PKG_SCRIPT_REL} must contain `{DUAL_LICENSE_SPDX}`"
    );
    assert!(
        finalize_script.contains(EXPECTED_NPM_GIT_REPO_URL),
        "{FINALIZE_WASM_PKG_SCRIPT_REL} must contain `{EXPECTED_NPM_GIT_REPO_URL}`"
    );
    let has_node_mjs_export = finalize_script.contains(EXPECTED_NODE_MJS_EXPORT)
        || (finalize_script.contains(NODE_MJS_FILENAME)
            && finalize_script.contains(NODE_MJS_INTERPOLATED_EXPORT));
    assert!(
        has_node_mjs_export,
        "{FINALIZE_WASM_PKG_SCRIPT_REL} must declare `{EXPECTED_NODE_MJS_EXPORT}`"
    );

    let daw_pkg_rel = "tona/web/pkg/package.json";
    if repo_root.join(daw_pkg_rel).is_file() {
        let _daw_pkg = assert_basic_package_json_dual_license(repo_root, daw_pkg_rel);
    }

    let embed_pkg_dir = repo_root.join("examples/web_embedding/pkg");
    if embed_pkg_dir.join("package.json").is_file() {
        verify_wasm_sdk_pkg_dir(&embed_pkg_dir);
    }
}

#[test]
fn npm_manifests_declare_dual_license_and_node_plus_browser_exports() {
    let root = workspace_root();
    verify_npm_manifests_at_root(&root);
}

fn setup_npm_fixture(pkg_json: &str, lock_json: Option<&str>) -> tempfile::TempDir {
    let temp = tempfile::tempdir().expect("create tempdir");
    fs::write(temp.path().join(PACKAGE_JSON_REL), pkg_json).expect("write root package.json");
    if let Some(lock) = lock_json {
        fs::write(temp.path().join(PACKAGE_LOCK_REL), lock).expect("write package-lock.json");
    }
    let scripts_dir = temp.path().join("scripts");
    fs::create_dir_all(&scripts_dir).expect("create scripts dir");
    fs::write(
        scripts_dir.join("finalize_tonband_wasm_pkg.mjs"),
        format!(
            r#"const L = "{DUAL_LICENSE_SPDX}";
const R = "{EXPECTED_NPM_GIT_REPO_URL}";
const E = "{EXPECTED_NODE_MJS_EXPORT}";
"#
        ),
    )
    .expect("write finalize script");
    temp
}

#[test]
fn verify_npm_manifests_at_root_passes_without_generated_pkg_dirs() {
    let temp = setup_npm_fixture(
        r#"{"name":"tona-workspace","license":"MIT OR Apache-2.0","devDependencies":{"typescript":"^5.8.0"}}"#,
        Some(
            r#"{"name":"tona-workspace","version":"0.1.0","lockfileVersion":3,"packages":{"":{"name":"tona-workspace","devDependencies":{"typescript":"^5.8.0"}},"node_modules/typescript":{"version":"5.9.3","integrity":"sha512-ok"}}}"#,
        ),
    );
    verify_npm_manifests_at_root(temp.path());
}

#[test]
#[should_panic(expected = "package-lock.json must not contain internal proxy")]
fn verify_npm_manifests_at_root_panics_when_lockfile_leaks_internal_proxy_url() {
    let temp = setup_npm_fixture(
        r#"{"name":"tona-workspace","license":"MIT OR Apache-2.0","devDependencies":{"typescript":"^5.8.0"}}"#,
        Some(
            r#"{"name":"tona-workspace","version":"0.1.0","lockfileVersion":3,"packages":{"":{"devDependencies":{"typescript":"^5.8.0"}},"node_modules/typescript":{"version":"5.9.3","resolved":"http://internal-registry.corp.example:999/ts.tgz"}}}"#,
        ),
    );
    verify_npm_manifests_at_root(temp.path());
}

#[test]
#[should_panic(expected = "malformed scoped tarball URL")]
fn verify_npm_manifests_at_root_panics_when_lockfile_has_duplicated_scope_tarball_url() {
    let temp = setup_npm_fixture(
        r#"{"name":"tona-workspace","license":"MIT OR Apache-2.0","devDependencies":{"typescript":"^5.8.0"}}"#,
        Some(
            r#"{"name":"tona-workspace","version":"0.1.0","lockfileVersion":3,"packages":{"":{"devDependencies":{"typescript":"^5.8.0"}},"node_modules/typescript":{"version":"5.9.3","resolved":"https://registry.npmjs.org/typescript/-/typescript-5.9.3.tgz"},"node_modules/@types/estree":{"version":"1.0.8","resolved":"https://registry.npmjs.org/@types/estree/-/@types/estree-1.0.8.tgz"}}}"#,
        ),
    );
    verify_npm_manifests_at_root(temp.path());
}

#[test]
#[should_panic(expected = "package-lock.json must not contain Windows workstation path")]
fn verify_npm_manifests_at_root_panics_when_lockfile_leaks_windows_user_path() {
    let win_json_escaped = format!(
        "{}:{}{}{}",
        'C', "\\\\", "Users", "\\\\alice\\\\cache\\\\typescript-5.9.3.tgz"
    );
    let lock = format!(
        "{{\"name\":\"tona-workspace\",\"version\":\"0.1.0\",\"lockfileVersion\":3,\"packages\":{{\"\":{{\"devDependencies\":{{\"typescript\":\"^5.8.0\"}}}},\"node_modules/typescript\":{{\"version\":\"5.9.3\",\"resolved\":\"file:///{win_json_escaped}\"}}}}}}"
    );
    let temp = setup_npm_fixture(
        r#"{"name":"tona-workspace","license":"MIT OR Apache-2.0","devDependencies":{"typescript":"^5.8.0"}}"#,
        Some(&lock),
    );
    verify_npm_manifests_at_root(temp.path());
}

#[test]
#[should_panic(expected = "devDependencies")]
fn verify_npm_manifests_at_root_panics_when_lockfile_dev_dependencies_drift() {
    let temp = setup_npm_fixture(
        r#"{"name":"tona-workspace","license":"MIT OR Apache-2.0","devDependencies":{"typescript":"^5.8.0","vitest":"^5.0.2"}}"#,
        Some(
            r#"{"name":"tona-workspace","version":"0.1.0","lockfileVersion":3,"packages":{"":{"devDependencies":{"vitest":"^5.0.2"}},"node_modules/vitest":{"version":"5.0.2"}}}"#,
        ),
    );
    verify_npm_manifests_at_root(temp.path());
}

#[test]
#[should_panic(expected = "package.json must specify")]
fn verify_npm_manifests_at_root_panics_when_root_package_license_invalid() {
    let temp = setup_npm_fixture(r#"{"name":"tona-workspace","license":"MIT"}"#, None);
    verify_npm_manifests_at_root(temp.path());
}

#[test]
#[should_panic(expected = "must specify `version`")]
fn non_dev_path_dependency_without_version_panics() {
    let manifest = "[package]\nname = \"sample_pub_crate\"\nversion = \"0.1.0\"\n[dev-dependencies]\ncyclic_helper = { path = \"../cyclic_helper\" }\n[dependencies]\ninternal_dep = { path = \"../internal_dep\", features = [\n  \"std\",\n] }\n";
    assert_non_dev_path_deps_specify_version("crates/sample_pub_crate/Cargo.toml", manifest);
}

#[test]
fn renamed_package_non_dev_path_dependency_with_version_passes() {
    let manifest = "[package]\nname = \"tona-sample\"\nversion = \"0.1.0\"\n[dependencies]\naudio_engine = { package = \"tonband\", path = \"../tonband\", version = \"0.1.0\", default-features = false, features = [\n  \"std\",\n] }\n";
    assert_non_dev_path_deps_specify_version("crates/tona_sample/Cargo.toml", manifest);
}

#[test]
fn manifest_declares_lib_target_handles_windows_crlf_line_endings() {
    let temp = tempfile::tempdir().expect("create tempdir");
    let crlf_manifest = "[package]\r\nname = \"sample\"\r\n\r\n[lib]\r\npath = \"custom.rs\"\r\n";
    assert!(manifest_declares_lib_target(temp.path(), crlf_manifest));
    let bin_only_manifest = "[package]\r\nname = \"sample\"\r\n\r\n[[bin]]\r\nname = \"cli\"\r\n";
    assert!(!manifest_declares_lib_target(
        temp.path(),
        bin_only_manifest
    ));
}

mod confidentiality;
