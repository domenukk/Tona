//! Integration test enforcing 1-to-1 synchronization between on-disk Tona/Rust/Node
//! examples and `examples/README.md` (plus `prometheus_lattice/README.md`,
//! `visuals/README.md`, `node_embedding/README.md`, and `web_embedding/README.md`),
//! strict `< 1,199`-line example size bounds, zero binary render artifacts in `examples/`,
//! and zero duplicate `.tona` files across `examples/` and `crates/tonalang/examples/`.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
};

const EXAMPLES_DIR: &str = "examples";
const CRATE_EXAMPLES_REL: &str = "crates/tonalang/examples";
const AUDIO_ENGINE_EXAMPLES_REL: &str = "crates/tonband/examples";
const NODE_EMBEDDING_DIR_REL: &str = "examples/node_embedding";
const WEB_EMBEDDING_DIR_REL: &str = "examples/web_embedding";
const WEB_EMBEDDING_PKG_DIR_NAME: &str = "pkg";
const ROOT_README_REL: &str = "examples/README.md";
const PROMETHEUS_README_REL: &str = "examples/prometheus_lattice/README.md";
const VISUALS_README_REL: &str = "examples/visuals/README.md";
const WEB_EMBEDDING_README_REL: &str = "examples/web_embedding/README.md";
const NODE_EMBEDDING_README_REL: &str = "examples/node_embedding/README.md";
const PROMETHEUS_DIR_PREFIX: &str = "examples/prometheus_lattice/";
const VISUALS_DIR_PREFIX: &str = "examples/visuals/";
const PROMETHEUS_MOVEMENTS_REL: &str = "examples/prometheus_lattice/movements";

const EXT_VS: &str = "tona";
const EXT_RS: &str = "rs";
const EXT_MJS: &str = "mjs";
const EXT_TS: &str = "ts";
const EXT_HTML: &str = "html";
const NODE_MODULES_DIR: &str = "node_modules";
const MAX_EXAMPLE_LINES: usize = 1_199;

const FORBIDDEN_MEDIA_EXTENSIONS: &[&str] = &[
    "m4a", "mp3", "mp4", "wav", "flac", "ogg", "aac", "webm", "mov", "mkv",
];

fn workspace_root() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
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
                    "Relative path escaped above workspace root: {}",
                    path.display()
                );
            }
            Component::Normal(part) => normalized.push(part),
            Component::RootDir | Component::Prefix(_) => {
                panic!(
                    "Expected workspace-relative path, got absolute component in {}",
                    path.display()
                );
            }
        }
    }
    normalized
}

fn to_posix_rel(root: &Path, full_path: &Path) -> String {
    let rel = full_path.strip_prefix(root).unwrap_or_else(|err| {
        panic!(
            "Path {} is outside workspace root {}: {err}",
            full_path.display(),
            root.display()
        )
    });
    let normalized = normalize_relative_path(rel);
    normalized
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

fn collect_files_recursive(
    dir: &Path,
    allowed_exts: &[&str],
    skip_dirs: &[&str],
    out: &mut BTreeSet<PathBuf>,
) {
    let entries =
        fs::read_dir(dir).unwrap_or_else(|err| panic!("Failed to read {}: {err}", dir.display()));
    for entry in entries {
        let path = entry
            .unwrap_or_else(|err| panic!("Failed to read entry in {}: {err}", dir.display()))
            .path();
        if let Some(name) = path.file_name().and_then(|n| n.to_str())
            && (name == NODE_MODULES_DIR || skip_dirs.contains(&name))
        {
            continue;
        }
        if path.is_dir() {
            collect_files_recursive(&path, allowed_exts, skip_dirs, out);
        } else if let Some(ext) = path.extension().and_then(|e| e.to_str())
            && allowed_exts
                .iter()
                .any(|allowed| ext.eq_ignore_ascii_case(allowed))
        {
            out.insert(path);
        }
    }
}

fn extract_markdown_links_in_line(line: &str) -> Vec<String> {
    let mut links = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            i += 1;
            while i < bytes.len() && bytes[i] != b'`' {
                i += 1;
            }
            i += 1;
            continue;
        }
        if bytes[i] == b'[' {
            let mut close_bracket = i + 1;
            while close_bracket < bytes.len() && bytes[close_bracket] != b']' {
                close_bracket += 1;
            }
            if close_bracket + 1 < bytes.len() && bytes[close_bracket + 1] == b'(' {
                let target_start = close_bracket + 2;
                let mut close_paren = target_start;
                while close_paren < bytes.len() && bytes[close_paren] != b')' {
                    close_paren += 1;
                }
                if close_paren < bytes.len() {
                    let raw = line[target_start..close_paren].trim();
                    let without_frag = raw.split('#').next().expect("split yields first segment");
                    if !without_frag.is_empty()
                        && !without_frag.starts_with("http://")
                        && !without_frag.starts_with("https://")
                        && !without_frag.starts_with("mailto:")
                    {
                        links.push(without_frag.to_string());
                    }
                    i = close_paren + 1;
                    continue;
                }
            }
        }
        i += 1;
    }
    links
}

fn parse_readme_targets(root: &Path, readme_rel: &str) -> BTreeSet<String> {
    let readme_full = root.join(readme_rel);
    let content = fs::read_to_string(&readme_full)
        .unwrap_or_else(|err| panic!("Failed to read {}: {err}", readme_full.display()));
    let readme_parent_rel = Path::new(readme_rel)
        .parent()
        .expect("README relative path has parent directory");

    let mut resolved_targets = BTreeSet::new();
    let mut in_code_fence = false;

    for (line_idx, line) in content.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_code_fence = !in_code_fence;
            continue;
        }
        if in_code_fence {
            continue;
        }

        let links = extract_markdown_links_in_line(trimmed);
        for raw_target in &links {
            let joined_rel = normalize_relative_path(&readme_parent_rel.join(raw_target));
            let target_full = root.join(&joined_rel);
            assert!(
                target_full.is_file(),
                "{readme_rel}:{} links to non-existent file '{}' (resolved: {})",
                line_idx + 1,
                raw_target,
                target_full.display()
            );
            resolved_targets.insert(to_posix_rel(root, &target_full));
        }
    }

    resolved_targets
}

#[test]
fn test_examples_readme_indexes_maintain_one_to_one_sync_with_disk() {
    let root = workspace_root();

    let root_targets = parse_readme_targets(&root, ROOT_README_REL);
    let prom_targets = parse_readme_targets(&root, PROMETHEUS_README_REL);
    let vis_targets = parse_readme_targets(&root, VISUALS_README_REL);
    let node_targets = parse_readme_targets(&root, NODE_EMBEDDING_README_REL);
    let web_targets = parse_readme_targets(&root, WEB_EMBEDDING_README_REL);

    for sub_readme in [
        PROMETHEUS_README_REL,
        VISUALS_README_REL,
        WEB_EMBEDDING_README_REL,
        NODE_EMBEDDING_README_REL,
    ] {
        assert!(
            root_targets.contains(sub_readme),
            "{ROOT_README_REL} must link directly to sub-index {sub_readme}"
        );
    }

    let mut all_indexed_examples = BTreeSet::new();
    for rel in root_targets
        .iter()
        .chain(prom_targets.iter())
        .chain(vis_targets.iter())
        .chain(node_targets.iter())
        .chain(web_targets.iter())
    {
        let path = Path::new(rel);
        if let Some(ext) = path.extension().and_then(|e| e.to_str())
            && (ext == EXT_VS || ext == EXT_RS || ext == EXT_MJS)
            && !rel.starts_with("examples/web_embedding/pkg/")
        {
            all_indexed_examples.insert(rel.clone());
        }
    }

    let mut disk_examples_paths = BTreeSet::new();
    collect_files_recursive(
        &root.join(EXAMPLES_DIR),
        &[EXT_VS],
        &[WEB_EMBEDDING_PKG_DIR_NAME],
        &mut disk_examples_paths,
    );
    collect_files_recursive(
        &root.join(CRATE_EXAMPLES_REL),
        &[EXT_VS, EXT_RS],
        &[],
        &mut disk_examples_paths,
    );
    collect_files_recursive(
        &root.join(AUDIO_ENGINE_EXAMPLES_REL),
        &[EXT_RS],
        &[],
        &mut disk_examples_paths,
    );
    collect_files_recursive(
        &root.join(NODE_EMBEDDING_DIR_REL),
        &[EXT_MJS],
        &[],
        &mut disk_examples_paths,
    );
    let disk_examples: BTreeSet<String> = disk_examples_paths
        .iter()
        .map(|p| to_posix_rel(&root, p))
        .collect();

    let unindexed_on_disk: Vec<&String> = disk_examples.difference(&all_indexed_examples).collect();
    let unexpected_indexed: Vec<&String> =
        all_indexed_examples.difference(&disk_examples).collect();

    assert!(
        unindexed_on_disk.is_empty() && unexpected_indexed.is_empty(),
        "1-to-1 sync mismatch between on-disk examples and examples READMEs:\n  unindexed on disk: {unindexed_on_disk:?}\n  unexpected indexed paths: {unexpected_indexed:?}"
    );

    // Enforce exact section/sub-README ownership for every example category.
    for rel in &disk_examples {
        let is_top_level_vs =
            rel.starts_with("examples/") && !rel["examples/".len()..].contains('/');
        let is_crate_example = rel.starts_with("crates/tonalang/examples/")
            || rel.starts_with("crates/tonband/examples/");
        if is_top_level_vs || is_crate_example {
            assert!(
                root_targets.contains(rel),
                "Example {rel} must be indexed directly in {ROOT_README_REL}"
            );
        }
        if rel.starts_with(PROMETHEUS_DIR_PREFIX) {
            assert!(
                prom_targets.contains(rel),
                "Prometheus Lattice file {rel} must be indexed in {PROMETHEUS_README_REL}"
            );
        }
        if rel.starts_with(VISUALS_DIR_PREFIX) {
            assert!(
                vis_targets.contains(rel),
                "Visual showcase {rel} must be indexed in {VISUALS_README_REL}"
            );
        }
        if rel.starts_with("examples/node_embedding/") {
            assert!(
                node_targets.contains(rel),
                "Node.js example {rel} must be indexed in {NODE_EMBEDDING_README_REL}"
            );
        }
    }

    // Enforce every hand-authored example file is strictly `< 1,199` lines.
    let mut line_budget_paths = disk_examples_paths;
    collect_files_recursive(
        &root.join(WEB_EMBEDDING_DIR_REL),
        &[EXT_TS, EXT_HTML, EXT_VS],
        &[WEB_EMBEDDING_PKG_DIR_NAME],
        &mut line_budget_paths,
    );

    let mut oversized = Vec::new();
    for full_path in &line_budget_paths {
        let rel = to_posix_rel(&root, full_path);
        let src = fs::read_to_string(full_path)
            .unwrap_or_else(|err| panic!("Failed to read {rel}: {err}"));
        let actual_lines = src.lines().count();
        if actual_lines >= MAX_EXAMPLE_LINES {
            oversized.push(format!(
                "{rel} has {actual_lines} lines (must be strictly < {MAX_EXAMPLE_LINES})"
            ));
        }
    }
    assert!(
        oversized.is_empty(),
        "Oversized example files exceeding strict < {MAX_EXAMPLE_LINES}-line cap:\n  {}",
        oversized.join("\n  ")
    );
}

#[test]
fn test_examples_directory_contains_zero_binary_render_artifacts() {
    let root = workspace_root();
    let mut media_artifacts = BTreeSet::new();
    collect_files_recursive(
        &root.join(EXAMPLES_DIR),
        FORBIDDEN_MEDIA_EXTENSIONS,
        &[],
        &mut media_artifacts,
    );
    let rel_artifacts: Vec<String> = media_artifacts
        .iter()
        .map(|p| to_posix_rel(&root, p))
        .collect();
    assert!(
        rel_artifacts.is_empty(),
        "Binary audio/video render artifacts must not be stored under examples/: {rel_artifacts:?}"
    );
}

#[test]
fn test_zero_duplicate_tona_examples_across_workspace_and_crate() {
    let root = workspace_root();
    let mut all_vs_files = BTreeSet::new();
    collect_files_recursive(&root.join(EXAMPLES_DIR), &[EXT_VS], &[], &mut all_vs_files);
    collect_files_recursive(
        &root.join(CRATE_EXAMPLES_REL),
        &[EXT_VS],
        &[],
        &mut all_vs_files,
    );

    let mut by_content: BTreeMap<Vec<u8>, Vec<String>> = BTreeMap::new();
    for full_path in &all_vs_files {
        let bytes = fs::read(full_path)
            .unwrap_or_else(|err| panic!("Failed to read {}: {err}", full_path.display()));
        by_content
            .entry(bytes)
            .or_default()
            .push(to_posix_rel(&root, full_path));
    }

    let exact_duplicates: Vec<Vec<String>> = by_content
        .into_values()
        .filter(|paths| paths.len() > 1)
        .collect();
    assert!(
        exact_duplicates.is_empty(),
        "Exact byte-for-byte duplicate .tona examples found: {exact_duplicates:?}"
    );

    // Prevent standalone vs crate/movement stem collisions (e.g., `virtue_odyssey_symphonic_electro.tona`,
    // `starlight_horizon_anthem.tona`, `05_speakeasy_hyperdrive.tona` vs `speakeasy_hyperdrive.tona`).
    let mut seen_canonical_stems: BTreeMap<String, String> = BTreeMap::new();
    for full_path in &all_vs_files {
        let rel = to_posix_rel(&root, full_path);
        let raw_stem = full_path
            .file_stem()
            .and_then(|s| s.to_str())
            .expect("UTF-8 .tona file stem");
        let canonical_stem = if rel.starts_with(PROMETHEUS_MOVEMENTS_REL)
            && raw_stem.len() > 3
            && raw_stem.as_bytes()[0].is_ascii_digit()
            && raw_stem.as_bytes()[1].is_ascii_digit()
            && raw_stem.as_bytes()[2] == b'_'
        {
            &raw_stem[3..]
        } else {
            raw_stem
        };
        if let Some(prev_rel) = seen_canonical_stems.insert(canonical_stem.to_string(), rel.clone())
        {
            panic!(
                "Duplicate canonical example stem '{canonical_stem}' across {prev_rel} and {rel}"
            );
        }
    }
}
