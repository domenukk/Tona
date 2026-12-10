//! Universal Sampler URI and Asset Resolution (SPEC §7).
//!
//! Resolves sample paths and pack specifiers to canonical network URLs,
//! internal package URIs, user uploads, or local filesystem paths.

use alloc::string::{String, ToString};

use crate::evaluator::Environment;

/// Resolves a raw sample path or URI to its canonical URI.
///
/// Supported schemes:
/// - `@pack/file.wav`: Resolves via registered `sample_pack` in the environment
///   or falls back to `tona://packs/{pack}/{file.wav}`.
/// - `@user/file.wav`: Resolves to `user://{file.wav}` for user uploads.
/// - `github:user/repo/path.wav` or `github:user/repo@branch/path.wav`: Resolves
///   to `https://raw.githubusercontent.com/{user}/{repo}/{branch_or_main}/{path.wav}`.
/// - `http://...` or `https://...`: Passes through as a remote URL.
/// - `user://...` or `tona://...`: Passes through as a custom scheme URI.
/// - Relative/absolute filesystem paths: Passes through normalized.
#[must_use]
pub fn resolve_sample_uri(raw_uri: &str, env: &Environment) -> String {
    let trimmed = raw_uri.trim();

    if let Some(rest) = trimmed.strip_prefix("github:") {
        return resolve_github_uri(rest);
    }

    if let Some(rest) = trimmed.strip_prefix('@') {
        return resolve_pack_or_user_uri(rest, env);
    }

    if trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("user://")
        || trimmed.starts_with("tona://")
    {
        return trimmed.to_string();
    }

    trimmed.to_string()
}

/// Maximum parent directory hops walked from `current_dir()` when locating bundled workspace
/// `assets/samples`, `assets/audio`, or `public/samples` directories without compile-time paths.
#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
const MAX_ANCESTOR_ASSET_ROOT_HOPS: usize = 5;

/// Finds bundled asset directories (`assets/samples`, `assets/audio`, `public/samples`) in the
/// nearest ancestor of `current_dir()` (e.g. when running from `vibe_daw/` or a release bundle
/// subdirectory without `CARGO_MANIFEST_DIR` set).
#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
#[must_use]
pub(crate) fn discover_ancestor_asset_roots() -> alloc::vec::Vec<std::path::PathBuf> {
    let cwd = match std::env::current_dir() {
        Ok(dir) => dir,
        Err(err) => {
            tracing::debug!(
                error = %err,
                "current_dir unavailable; skipping ancestor asset root discovery"
            );
            return alloc::vec::Vec::new();
        }
    };
    let mut roots = alloc::vec::Vec::new();
    for ancestor in cwd.ancestors().skip(1).take(MAX_ANCESTOR_ASSET_ROOT_HOPS) {
        let mut found_here = false;
        for rel in ["assets/samples", "assets/audio", "public/samples"] {
            let candidate = ancestor.join(rel);
            if candidate.is_dir() {
                roots.push(candidate);
                found_here = true;
            }
        }
        if found_here {
            break;
        }
    }
    roots
}

/// Resolves a relative sample file path against:
/// 1. `<project_dir>/<path>`
/// 2. `<project_dir>/audio/<path>` (`SPEC.md` §14.1 & §14.2)
/// 3. `<project_dir>/.tona/samples/<path>`
/// 4. Bundled `assets/samples/<path>`
///
/// Returns `Ok(resolved_path)` if the file is found.
///
/// # Errors
///
/// Returns `Err(searched_paths)` containing all candidate locations searched if the file does not exist.
#[cfg(feature = "std")]
pub fn resolve_relative_sample_path(
    raw_path: &str,
    project_dir: Option<&std::path::Path>,
) -> Result<String, alloc::vec::Vec<std::path::PathBuf>> {
    let rel_path = std::path::Path::new(raw_path);
    let p_dir = project_dir.map_or_else(
        || match std::env::current_dir() {
            Ok(cwd) => cwd,
            Err(err) => {
                tracing::debug!(error = %err, "current_dir unavailable; resolving samples against '.'");
                std::path::PathBuf::from(".")
            }
        },
        std::path::Path::to_path_buf,
    );

    #[cfg(not(target_arch = "wasm32"))]
    let manifest_dir = std::env::var_os("CARGO_MANIFEST_DIR").map(std::path::PathBuf::from);
    #[cfg(not(target_arch = "wasm32"))]
    let manifest_root = manifest_dir.as_ref().map(|d| d.join("../.."));

    let mut searched = alloc::vec::Vec::new();

    // 1. <project_dir>/<path>
    let p1 = p_dir.join(rel_path);
    searched.push(p1.clone());
    if p1.is_file() {
        return Ok(canonicalize_matched_sample_path(p1));
    }

    // 2. <project_dir>/audio/<path> (SPEC.md §14.1 & §14.2)
    let p_audio = p_dir.join("audio").join(rel_path);
    searched.push(p_audio.clone());
    if p_audio.is_file() {
        return Ok(canonicalize_matched_sample_path(p_audio));
    }

    // 2b. <project_dir>/samples/<path> (canonical exported project trees)
    let p_samples = p_dir.join("samples").join(rel_path);
    searched.push(p_samples.clone());
    if p_samples.is_file() {
        return Ok(canonicalize_matched_sample_path(p_samples));
    }

    // 3. <project_dir>/.tona/samples/<path>
    let p2 = p_dir.join(".tona/samples").join(rel_path);
    searched.push(p2.clone());
    if p2.is_file() {
        return Ok(canonicalize_matched_sample_path(p2));
    }

    // 4. bundled assets/samples/<path>, assets/audio/<path>, uploaded samples, and public/samples/<path>
    let bundled_candidates = {
        #[cfg(not(target_arch = "wasm32"))]
        let mut cands = alloc::vec![
            std::path::PathBuf::from("audio").join(rel_path),
            p_dir.join("assets/samples").join(rel_path),
            std::path::PathBuf::from("assets/samples").join(rel_path),
            p_dir.join("assets/audio").join(rel_path),
            std::path::PathBuf::from("assets/audio").join(rel_path),
            crate::runtime::uploaded_samples_dir().join(rel_path),
            std::path::PathBuf::from(crate::runtime::UPLOADED_SAMPLES_DIR).join(rel_path),
            p_dir.join("public/samples").join(rel_path),
            std::path::PathBuf::from("public/samples").join(rel_path),
        ];
        #[cfg(target_arch = "wasm32")]
        let cands = alloc::vec![
            std::path::PathBuf::from("audio").join(rel_path),
            p_dir.join("assets/samples").join(rel_path),
            std::path::PathBuf::from("assets/samples").join(rel_path),
            p_dir.join("assets/audio").join(rel_path),
            std::path::PathBuf::from("assets/audio").join(rel_path),
            crate::runtime::uploaded_samples_dir().join(rel_path),
            std::path::PathBuf::from(crate::runtime::UPLOADED_SAMPLES_DIR).join(rel_path),
            p_dir.join("public/samples").join(rel_path),
            std::path::PathBuf::from("public/samples").join(rel_path),
        ];
        #[cfg(not(target_arch = "wasm32"))]
        {
            for ancestor_root in discover_ancestor_asset_roots() {
                cands.push(ancestor_root.join(rel_path));
            }
            if std::path::Path::new("../Cargo.toml").is_file() {
                cands.push(std::path::PathBuf::from("../assets/samples").join(rel_path));
                cands.push(std::path::PathBuf::from("../assets/audio").join(rel_path));
                cands.push(std::path::PathBuf::from("../public/samples").join(rel_path));
            }
            if let Some(root) = manifest_root.as_ref() {
                cands.push(root.join("assets/samples").join(rel_path));
                cands.push(root.join("assets/audio").join(rel_path));
                cands.push(root.join("public/samples").join(rel_path));
            }
            if let Some(dir) = manifest_dir.as_ref() {
                cands.push(dir.join("tests/assets").join(rel_path));
            }
        }
        cands
    };

    for b in bundled_candidates {
        if !searched.contains(&b) {
            searched.push(b.clone());
        }
        if b.is_file() {
            return Ok(canonicalize_matched_sample_path(b));
        }
    }

    Err(searched)
}

/// Resolves a relative `.nam` neural amp model file path against project and bundled model roots.
///
/// Search order:
/// 1. `<project_dir>/<path>` (or absolute `<path>`)
/// 2. `<project_dir>/models/<path>`, `<project_dir>/amps/<path>`, `<project_dir>/.tona/models/<path>`
/// 3. Uploaded samples directory (`<uploaded>/<path>`)
/// 4. Bundled `assets/models/<path>`, `assets/nam/<path>`, `public/models/<path>`
///
/// # Errors
/// Returns `Err(searched_paths)` when the model file does not exist in any candidate directory.
#[cfg(feature = "std")]
pub fn resolve_relative_model_path(
    raw_path: &str,
    project_dir: Option<&std::path::Path>,
) -> Result<String, alloc::vec::Vec<std::path::PathBuf>> {
    let trimmed = raw_path.trim();
    let rel_path = std::path::Path::new(trimmed);
    if rel_path.is_absolute() && rel_path.is_file() {
        return Ok(canonicalize_matched_sample_path(rel_path.to_path_buf()));
    }
    let p_dir = project_dir.map_or_else(
        || match std::env::current_dir() {
            Ok(cwd) => cwd,
            Err(err) => {
                tracing::debug!(error = %err, "current_dir unavailable; resolving models against '.'");
                std::path::PathBuf::from(".")
            }
        },
        std::path::Path::to_path_buf,
    );
    let mut searched = alloc::vec::Vec::new();
    let direct_candidates = [
        p_dir.join(rel_path),
        p_dir.join("models").join(rel_path),
        p_dir.join("amps").join(rel_path),
        p_dir.join(".tona/models").join(rel_path),
        p_dir.join("assets/models").join(rel_path),
        p_dir.join("assets/nam").join(rel_path),
        std::path::PathBuf::from("assets/models").join(rel_path),
        std::path::PathBuf::from("assets/nam").join(rel_path),
        std::path::PathBuf::from("public/models").join(rel_path),
    ];
    for cand in direct_candidates {
        if !searched.contains(&cand) {
            searched.push(cand.clone());
        }
        if cand.is_file() {
            return Ok(canonicalize_matched_sample_path(cand));
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        if std::path::Path::new("../Cargo.toml").is_file() {
            for rel in ["../assets/models", "../assets/nam"] {
                let cand = std::path::PathBuf::from(rel).join(rel_path);
                if !searched.contains(&cand) {
                    searched.push(cand.clone());
                }
                if cand.is_file() {
                    return Ok(canonicalize_matched_sample_path(cand));
                }
            }
        }
        if let Some(dir) = std::env::var_os("CARGO_MANIFEST_DIR").map(std::path::PathBuf::from) {
            let root = dir.join("../..");
            for rel in ["assets/models", "assets/nam"] {
                let cand = root.join(rel).join(rel_path);
                if !searched.contains(&cand) {
                    searched.push(cand.clone());
                }
                if cand.is_file() {
                    return Ok(canonicalize_matched_sample_path(cand));
                }
            }
        }
    }
    Err(searched)
}

#[cfg(feature = "std")]
fn canonicalize_matched_sample_path(path: std::path::PathBuf) -> String {
    match std::fs::canonicalize(&path) {
        Ok(canon) => canon.to_string_lossy().into_owned(),
        Err(err) => {
            tracing::debug!(
                path = %path.display(),
                error = %err,
                "Failed canonicalizing matched sample path; returning raw path"
            );
            path.to_string_lossy().into_owned()
        }
    }
}

fn resolve_github_uri(rest: &str) -> String {
    // Format: user/repo/path or user/repo@branch/path
    let parts: alloc::vec::Vec<&str> = rest.splitn(3, '/').collect();
    if parts.len() < 3 {
        return alloc::format!("https://raw.githubusercontent.com/{rest}");
    }
    let user = parts[0];
    let repo_and_branch = parts[1];
    let file_path = parts[2];

    let (repo, branch) = if let Some((r, b)) = repo_and_branch.split_once('@') {
        (r, b)
    } else {
        (repo_and_branch, "main")
    };

    alloc::format!("https://raw.githubusercontent.com/{user}/{repo}/{branch}/{file_path}")
}

fn resolve_pack_or_user_uri(rest: &str, env: &Environment) -> String {
    let (pack_name, file_path) = match rest.split_once('/') {
        Some((p, f)) => (p, f),
        None => (rest, ""),
    };

    if pack_name.eq_ignore_ascii_case("user") {
        return alloc::format!("user://{file_path}");
    }

    if let Some(source) = env.sample_packs().get(pack_name) {
        let clean_source = source.trim_end_matches('/');
        if file_path.is_empty() {
            clean_source.to_string()
        } else {
            alloc::format!("{clean_source}/{file_path}")
        }
    } else if file_path.is_empty() {
        alloc::format!("tona://packs/{pack_name}")
    } else {
        alloc::format!("tona://packs/{pack_name}/{file_path}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_resolve_github_uri_default_main() {
        let env = Environment::new();
        let uri = resolve_sample_uri("github:user/drums/acoustic_kick.wav", &env);
        assert_eq!(
            uri,
            "https://raw.githubusercontent.com/user/drums/main/acoustic_kick.wav"
        );
    }

    #[test]
    fn test_resolve_github_uri_custom_branch() {
        let env = Environment::new();
        let uri = resolve_sample_uri("github:producer/packs@dev/808/snare.wav", &env);
        assert_eq!(
            uri,
            "https://raw.githubusercontent.com/producer/packs/dev/808/snare.wav"
        );
    }

    #[test]
    fn test_resolve_registered_sample_pack() {
        let mut env = Environment::new();
        env.register_sample_pack(
            "vintage_909".to_string(),
            "https://cdn.tona.io/packs/909".to_string(),
        );
        let uri = resolve_sample_uri("@vintage_909/kick.wav", &env);
        assert_eq!(uri, "https://cdn.tona.io/packs/909/kick.wav");
    }

    #[test]
    fn test_resolve_unregistered_sample_pack_fallback() {
        let env = Environment::new();
        let uri = resolve_sample_uri("@custom_pack/break.wav", &env);
        assert_eq!(uri, "tona://packs/custom_pack/break.wav");
    }

    #[test]
    fn test_resolve_user_upload() {
        let env = Environment::new();
        let uri = resolve_sample_uri("@user/my_vocal_chop.wav", &env);
        assert_eq!(uri, "user://my_vocal_chop.wav");
    }

    #[test]
    fn test_resolve_http_and_passthrough() {
        let env = Environment::new();
        let https = "https://example.com/audio/sample.wav";
        assert_eq!(resolve_sample_uri(https, &env), https);

        let local = "./samples/local_kick.wav";
        assert_eq!(resolve_sample_uri(local, &env), local);
    }
}
