use std::{collections::HashMap, env, fmt::Write as _, fs, io::Write, path::Path};

fn minify_json_preserving_strings(src: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(src.len());
    let mut in_string = false;
    let mut escaped = false;
    for &byte in src {
        if in_string {
            out.push(byte);
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
        } else {
            if matches!(byte, b' ' | b'\t' | b'\n' | b'\r') {
                continue;
            }
            out.push(byte);
            if byte == b'"' {
                in_string = true;
            }
        }
    }
    assert!(
        !in_string && !escaped,
        "Malformed JSON input to minify_json_preserving_strings: unterminated string literal or trailing escape"
    );
    out
}

fn emit_compressed_presets(out_dir: &Path) {
    let presets_dir = Path::new("../../assets/presets");
    println!("cargo:rerun-if-changed=../../assets/presets");
    let compressed_dir = out_dir.join("compressed_presets");
    fs::create_dir_all(&compressed_dir).expect("create OUT_DIR/compressed_presets");
    let entries = fs::read_dir(presets_dir).expect("read ../../assets/presets directory");
    let mut preset_paths = Vec::new();
    for entry in entries {
        let entry = entry.expect("read preset dir entry");
        let path = entry.path();
        if path.is_file() && path.extension().and_then(|s| s.to_str()) == Some("json") {
            preset_paths.push(path);
        }
    }
    preset_paths.sort();
    for path in preset_paths {
        println!("cargo:rerun-if-changed={}", path.display());
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .expect("preset json file stem");
        let raw_bytes = fs::read(&path).expect("read preset json bytes");
        let minified = minify_json_preserving_strings(&raw_bytes);
        std::str::from_utf8(&minified).expect("minified preset json must be valid UTF-8");
        let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        encoder
            .write_all(&minified)
            .expect("zlib-compress minified preset json");
        let compressed = encoder
            .finish()
            .expect("finish zlib-compressing minified preset json");
        fs::write(compressed_dir.join(format!("{stem}.zlib")), compressed)
            .expect("write compressed preset zlib");
    }
}

fn main() {
    println!("cargo:rerun-if-changed=src/modules");
    println!("cargo:rerun-if-changed=../../docs/modules");

    let out_dir = env::var_os("OUT_DIR").unwrap();
    let shader_cfg = wgsl_tmpl::build_support::EmbedConfig::with_precompiled_points(
        wgsl_tmpl::build_support::PrecompiledPointsMode::Always,
    )
    .with_include_dir("../vut/shaders/include");
    if let Err(err) = wgsl_tmpl::build_support::embed_shader_dir_with_config(
        "shaders",
        "tonarack_shaders",
        shader_cfg,
    ) {
        panic!("failed to validate and embed tonarack `.tmpl.wesl` shaders: {err}");
    }
    emit_compressed_presets(Path::new(&out_dir));
    let dest_path = Path::new(&out_dir).join("generated_registry.rs");
    let mut out_file = fs::File::create(&dest_path).unwrap();

    let modules_dir = Path::new("src/modules");
    if !modules_dir.exists() {
        return;
    }

    // 1. Parse src/modules/mod.rs to find any single- or multi-line #[cfg(...)] attributes.
    let mut module_cfgs = HashMap::new();
    // NOLINT: best-effort parse of per-module #[cfg] attributes; if mod.rs is unreadable the map stays empty and codegen falls back to module-level cfgs — a safe degradation for this build script.
    if let Ok(mod_rs) = fs::read_to_string(modules_dir.join("mod.rs")) {
        let mut current_cfg: Option<String> = None;
        let mut pending_cfg = String::new();
        let mut bracket_depth: i32 = 0;
        for line in mod_rs.lines() {
            let line = line.trim();
            if bracket_depth > 0 {
                if !pending_cfg.is_empty() {
                    pending_cfg.push(' ');
                }
                pending_cfg.push_str(line);
                for ch in line.chars() {
                    if ch == '[' {
                        bracket_depth += 1;
                    } else if ch == ']' {
                        bracket_depth -= 1;
                    }
                }
                if bracket_depth <= 0 {
                    current_cfg = Some(std::mem::take(&mut pending_cfg));
                    bracket_depth = 0;
                }
            } else if line.starts_with("#[cfg") {
                pending_cfg.clear();
                pending_cfg.push_str(line);
                bracket_depth = 0;
                for ch in line.chars() {
                    if ch == '[' {
                        bracket_depth += 1;
                    } else if ch == ']' {
                        bracket_depth -= 1;
                    }
                }
                if bracket_depth <= 0 {
                    current_cfg = Some(std::mem::take(&mut pending_cfg));
                    bracket_depth = 0;
                }
            } else if line.starts_with("pub mod ") {
                let mod_name = line.strip_prefix("pub mod ").unwrap().trim_end_matches(';');
                if let Some(cfg) = &current_cfg {
                    module_cfgs.insert(mod_name.to_string(), cfg.clone());
                }
                current_cfg = None;
            } else if !line.starts_with("#[doc") && !line.starts_with("///") && !line.is_empty() {
                current_cfg = None;
            }
        }
    }

    // 2. Scan .rs files for `impl TonaRackModule for X` and `define_simple_module!(X, ...)`.
    let mut registrations = Vec::new();
    let mut dirs_to_visit = vec![modules_dir.to_path_buf()];

    while let Some(dir) = dirs_to_visit.pop() {
        // NOLINT: best-effort recursive scan of src/modules for module registrations; an unreadable directory is simply skipped, matching the build script's "discover what exists" behavior.
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    dirs_to_visit.push(path);
                } else if path.is_file() && path.extension().and_then(|s| s.to_str()) == Some("rs")
                {
                    let content = match fs::read_to_string(&path) {
                        Ok(content) => content,
                        Err(err) => {
                            println!(
                                "cargo:warning=Failed to read module source {}: {err}",
                                path.display()
                            );
                            continue;
                        }
                    };
                    let lines: Vec<&str> = content.lines().collect();
                    for i in 0..lines.len() {
                        let line = lines[i];
                        // Pattern 1: manual `impl TonaRackModule for StructName`
                        let struct_name = if line.contains("impl")
                            && line.contains("TonaRackModule")
                            && line.contains("for")
                            && !line.trim().starts_with("//")
                            && let Some(after_for) = line.split("for ").nth(1)
                        {
                            let name = after_for
                                .split_whitespace()
                                .next()
                                .unwrap_or("")
                                .trim_matches('{');
                            if name.is_empty() {
                                None
                            } else {
                                Some(name.to_string())
                            }
                        }
                        // Pattern 2: `define_simple_module!(StructName, ...)`
                        // Handles both single-line and multiline (struct name on next line).
                        else if let Some(rest) = line
                            .trim()
                            .strip_prefix("crate::define_simple_module!(")
                            .or_else(|| line.trim().strip_prefix("define_simple_module!("))
                        {
                            let rest = rest.trim();
                            if rest.is_empty() || rest.starts_with("//") {
                                // Struct name is on the next line
                                if i + 1 < lines.len() {
                                    let next = lines[i + 1].trim().trim_end_matches(',');
                                    if next.is_empty() {
                                        None
                                    } else {
                                        Some(next.to_string())
                                    }
                                } else {
                                    None
                                }
                            } else {
                                let name = rest.split(',').next().unwrap_or("").trim();
                                if name.is_empty() {
                                    None
                                } else {
                                    Some(name.to_string())
                                }
                            }
                        } else {
                            None
                        };

                        if let Some(struct_name) = struct_name {
                            // Look back from the current line for #[cfg(...)] attributes
                            // on the impl/struct itself (not just at module level).
                            let mut item_cfg = None;
                            let mut k = i.wrapping_sub(1);
                            while k < i {
                                let prev = lines[k].trim();
                                if prev.starts_with("#[cfg(") {
                                    item_cfg = Some(prev.to_string());
                                    break;
                                } else if prev.starts_with("#[")
                                    || prev.starts_with("///")
                                    || prev.starts_with("//!")
                                    || prev.is_empty()
                                {
                                    // Skip other attributes, doc comments, blank lines
                                    k = k.wrapping_sub(1);
                                } else {
                                    break;
                                }
                            }

                            let relative = path.strip_prefix("src/modules").unwrap();
                            let mut mod_path = relative.to_string_lossy().to_string();

                            // Normalize path
                            if mod_path.ends_with("/mod.rs") || mod_path.ends_with("\\mod.rs") {
                                mod_path = mod_path.replace("/mod.rs", "").replace("\\mod.rs", "");
                            } else if std::path::Path::new(&mod_path)
                                .extension()
                                .is_some_and(|ext| ext.eq_ignore_ascii_case("rs"))
                            {
                                mod_path = mod_path.replace(".rs", "");
                            }
                            let rust_mod_path = mod_path.replace(['/', '\\'], "::");

                            if !rust_mod_path.is_empty() {
                                // Find root module name (e.g. "clap_host" from "clap_host::something")
                                let root_mod =
                                    rust_mod_path.split("::").next().unwrap_or(&rust_mod_path);
                                // Use item-level cfg if present, otherwise fall back to module-level cfg
                                let cfg = item_cfg.as_ref().or_else(|| module_cfgs.get(root_mod));

                                let mut reg_code = String::new();
                                if let Some(c) = cfg {
                                    writeln!(reg_code, "    {c}").unwrap();
                                }
                                write!(
                                    reg_code,
                                    "    registry.register::<crate::modules::{root_mod}::{struct_name}>();"
                                ).unwrap();
                                registrations.push((root_mod.to_string(), reg_code));
                                break;
                            }
                        }
                    }
                }
            }
        }
    }

    // Sort to keep it deterministic
    registrations.sort_by(|a, b| a.0.cmp(&b.0));

    writeln!(
        out_file,
        "pub fn auto_register_modules(registry: &mut crate::core::module::ModuleRegistry) {{"
    )
    .unwrap();
    for (_, reg) in registrations {
        writeln!(out_file, "{reg}").unwrap();
    }
    writeln!(out_file, "}}").unwrap();

    // 3. Emit compile-time embedded markdown resolver for docs/modules/*.md
    let docs_dir = Path::new("../../docs/modules");
    let mut doc_stems = Vec::new();
    // NOLINT: best-effort scan of docs/modules during build script execution
    if let Ok(entries) = fs::read_dir(docs_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file()
                && path.extension().and_then(|s| s.to_str()) == Some("md")
                && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                && stem != "README"
            {
                doc_stems.push(stem.to_string());
            }
        }
    }
    doc_stems.sort();

    writeln!(
        out_file,
        "
fn doc_name_to_key(name: &str) -> String {{
    match name {{
        \"AudioInput\" | \"Audio Input\" => return \"audio_in\".to_string(),
        \"SandboxedVst3\" => return \"vst3\".to_string(),
        \"Tape Vibe\" => return \"tape_effect\".to_string(),
        \"AudioUnit\" => return \"au\".to_string(),
        \"Note to Freq\" => return \"midi_utilities\".to_string(),
        \"Tuning Fork\" => return \"tuning_node\".to_string(),
        \"Granular Sampler\" => return \"granular\".to_string(),
        \"Multi-Tap Delay\" => return \"multitap_delay\".to_string(),
        \"Lo-Fi Deck\" => return \"lofi_deck\".to_string(),
        \"Hi-Hat Synth\" => return \"hihat_synth\".to_string(),
        \"DJ Isolator EQ\" => return \"dj_eq\".to_string(),
        \"DJ Stems Auto Duck\" => return \"dj_stems_auto\".to_string(),
        \"DJ Timecode Decoder\" => return \"dj_timecode\".to_string(),
        \"Mid/Side\" => return \"mid_side\".to_string(),
        \"Wavefield Synthesis\" => return \"wfs\".to_string(),
        _ => {{}}
    }}
    let mut result = String::new();
    let mut prev_is_upper_or_sep = true;
    for c in name.chars() {{
        if c.is_uppercase() {{
            if !prev_is_upper_or_sep {{
                result.push('_');
            }}
            result.push(c.to_ascii_lowercase());
            prev_is_upper_or_sep = true;
        }} else if c == ' ' || c == '-' || c == '_' {{
            result.push('_');
            prev_is_upper_or_sep = true;
        }} else {{
            result.push(c);
            prev_is_upper_or_sep = false;
        }}
    }}
    result
}}

/// Resolves a module documentation string or `docs/modules/*.md` path to its embedded Markdown content.
#[must_use]
pub fn resolve_embedded_module_doc(raw_doc: &'static str, module_name: &str) -> &'static str {{
    let trimmed = raw_doc.trim();
    if !trimmed.is_empty()
        && !trimmed.starts_with(\"docs/modules/\")
        && !std::path::Path::new(trimmed)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case(\"md\"))
    {{
        return raw_doc;
    }}
    let key = if let Some(stripped) = trimmed.strip_prefix(\"docs/modules/\").and_then(|s| s.strip_suffix(\".md\")) {{
        match stripped {{
            \"note_to_frequency\" => \"midi_utilities\".to_string(),
            \"sequencer\" => \"universal_sequencer\".to_string(),
            \"test_vis\" => \"visualizer\".to_string(),
            \"tuning\" => \"tuning_node\".to_string(),
            other => other.to_string(),
        }}
    }} else if !module_name.is_empty() {{
        doc_name_to_key(module_name)
    }} else {{
        return raw_doc;
    }};
    match key.as_str() {{"
    )
    .unwrap();

    for stem in &doc_stems {
        writeln!(
            out_file,
            "        \"{stem}\" => include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/../../docs/modules/{stem}.md\")),"
        )
        .unwrap();
    }

    writeln!(
        out_file,
        "        _ => raw_doc,
    }}
}}"
    )
    .unwrap();
}
