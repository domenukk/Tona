//! In-memory virtual `.tona` module import resolution (`std` and `no_std`/`wasm32`).
//!
//! Enables multi-file songs and studio examples (`use "lib/..."`, `use "visuals/viz_library.tona"`,
//! `use "../lib/leitmotifs.tona"`, `use "movements/..."`) to compile, inspect, render, and play
//! inside WebAssembly, Android, and sandboxed runtimes without host filesystem access.

use alloc::{boxed::Box, collections::BTreeMap, format, string::String, vec::Vec};

use hashbrown::HashSet;

use super::{
    Environment, Evaluator, attach_module_lexical_scope, collect_module_bound_names,
    strip_unmodified_inherited_bindings,
};
use crate::types::{Diagnostic, SourceLocation, UseItem, constants::SEVERITY_ERROR};

const MAIN_WORKSPACE_KEY: &str = "main.tona";
const TRACKS_PREFIX: &str = "tracks/";
const TONA_EXTENSION: &str = ".tona";
const MAX_VIRTUAL_IMPORT_DEPTH: usize = 32;

/// Returns `true` when `key` identifies an in-memory companion `.tona` library/movement file
/// (distinct from `main.tona`, `tracks/*.tona` lane projections, and `patches/*.json`).
#[must_use]
pub fn is_virtual_import_file_key(key: &str) -> bool {
    let trimmed = key.trim();
    !trimmed.is_empty()
        && !trimmed.starts_with('/')
        && !trimmed.contains('\0')
        && trimmed != MAIN_WORKSPACE_KEY
        && !trimmed.starts_with(TRACKS_PREFIX)
        && trimmed.ends_with(TONA_EXTENSION)
}

/// Returns `true` when `workspace_files` contains at least one companion `.tona` module file.
#[must_use]
pub fn has_virtual_import_files(workspace_files: &BTreeMap<String, String>) -> bool {
    workspace_files
        .keys()
        .any(|k| is_virtual_import_file_key(k))
}

/// Normalizes a `/` or `\`-separated relative virtual path, resolving `.` and `..` lexically.
/// Returns `None` if the path is empty, absolute, contains NUL, or escapes above the virtual root.
#[must_use]
pub(crate) fn normalize_virtual_rel_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return None;
    }
    let slash = trimmed.replace('\\', "/");
    if slash.starts_with('/') {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for seg in slash.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            normal => parts.push(normal),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Returns the parent directory prefix of a normalized virtual key (or `""` for root-level files).
#[must_use]
pub(crate) fn virtual_parent_dir(key: &str) -> String {
    key.rsplit_once('/')
        .map_or_else(String::new, |(parent, _)| String::from(parent))
}

impl Evaluator {
    /// Resolves `raw_path` against `self.virtual_files` and `self.virtual_dir_stack`.
    #[must_use]
    pub(crate) fn resolve_virtual_import_path(&self, raw_path: &str) -> Option<String> {
        if self.virtual_files.is_empty() {
            return None;
        }
        let cleaned = raw_path.trim().replace('\\', "/");
        if cleaned.is_empty() || cleaned.starts_with('/') || cleaned.contains('\0') {
            return None;
        }

        // 1. Relative to active virtual directory stack (innermost first), e.g.
        //    `movements/01.tona` importing `../lib/leitmotifs.tona` -> `lib/leitmotifs.tona`.
        for dir in self.virtual_dir_stack.iter().rev() {
            let joined = if dir.is_empty() {
                cleaned.clone()
            } else {
                format!("{dir}/{cleaned}")
            };
            if let Some(norm) = normalize_virtual_rel_path(&joined)
                && self.virtual_files.contains_key(&norm)
            {
                return Some(norm);
            }
        }

        // 2. Normalized path from the virtual workspace root (e.g. `lib/rack.tona`,
        //    `visuals/viz_library.tona`, `movements/01.tona`).
        if let Some(norm) = normalize_virtual_rel_path(&cleaned)
            && self.virtual_files.contains_key(&norm)
        {
            return Some(norm);
        }

        // 3. Exact caller-supplied virtual key (e.g. standalone movement file whose closed
        //    virtual map explicitly bundles `"../lib/leitmotifs.tona"`).
        if self.virtual_files.contains_key(&cleaned) {
            return Some(cleaned);
        }

        // 4. Leading `../` stripped when caller stored companion files at root (`lib/leitmotifs.tona`)
        //    for a standalone sub-directory example that writes `use "../lib/leitmotifs.tona"`.
        let stripped = cleaned.trim_start_matches("../");
        if stripped != cleaned
            && let Some(norm) = normalize_virtual_rel_path(stripped)
            && self.virtual_files.contains_key(&norm)
        {
            return Some(norm);
        }

        None
    }

    /// Attempts to evaluate `use "<path_or_url>"` from `self.virtual_files`.
    /// Returns `true` if handled (whether evaluation succeeded or produced a virtual-import
    /// diagnostic), or `false` if no matching virtual file exists (allowing host-fs fallback).
    pub(crate) fn try_eval_virtual_use_file(
        &mut self,
        path_or_url: &str,
        items: Option<&[UseItem]>,
        alias: Option<&str>,
        loc: &SourceLocation,
        env: &mut Environment,
    ) -> bool {
        let Some(key) = self.resolve_virtual_import_path(path_or_url) else {
            return false;
        };

        if self.loading_virtual_stack.contains(&key) {
            self.diagnostics.push(Diagnostic::new(
                format!("Circular module import detected for '{path_or_url}'"),
                loc.line.max(1),
                loc.column.max(1),
                SEVERITY_ERROR,
            ));
            return true;
        }
        if self.loading_virtual_stack.len() >= MAX_VIRTUAL_IMPORT_DEPTH {
            self.diagnostics.push(Diagnostic::new(
                format!("Module import nesting limit exceeded for '{path_or_url}'"),
                loc.line.max(1),
                loc.column.max(1),
                SEVERITY_ERROR,
            ));
            return true;
        }

        if alias.is_none()
            && items.is_none()
            && let Some(cached_env) = self.loaded_virtual_modules.get(&key).cloned()
        {
            self.apply_module_import(Box::new(cached_env), path_or_url, items, alias, loc, env);
            return true;
        }

        let Some(source_code) = self.virtual_files.get(&key).cloned() else {
            return false;
        };

        let tokens = match crate::lexer::Lexer::new(&source_code).tokenize() {
            Ok(toks) => toks,
            Err(lex_err) => {
                self.diagnostics.push(Diagnostic::new(
                    format!("Lexer error in imported module '{path_or_url}': {lex_err}"),
                    loc.line.max(1),
                    loc.column.max(1),
                    SEVERITY_ERROR,
                ));
                return true;
            }
        };

        let mut parser = crate::parser::Parser::new(tokens);
        let prog = parser.parse();
        let parsed_scoped_kits = parser.take_scoped_kits();
        for diag in parser.diagnostics {
            self.diagnostics.push(diag);
        }

        let parent_dir = virtual_parent_dir(&key);
        self.virtual_dir_stack.push(parent_dir);
        self.loading_virtual_stack.push(key.clone());

        let snapshot = self.capture_module_snapshot(env);
        let declared_names = collect_module_bound_names(&prog.body);

        let mut file_env = env.clone();
        for stmt in &prog.body {
            self.eval_statement(stmt, &mut file_env);
        }
        file_env.register_scoped_kits(parsed_scoped_kits);

        let imported_sections: HashSet<String> = self
            .recorded_sections
            .keys()
            .map(|s| s.to_ascii_lowercase())
            .collect();
        for stmt in &prog.body {
            self.validate_statement_diagnostics(stmt, &file_env, &imported_sections, false);
        }

        if let Some(mod_alias) = alias {
            self.namespace_module_scope(mod_alias, &snapshot, &declared_names, &mut file_env);
            file_env.prefix_new_scoped_kit_nodes(mod_alias, &snapshot.pre_nodes);
            attach_module_lexical_scope(&mut file_env);
        } else {
            strip_unmodified_inherited_bindings(&mut file_env, &snapshot, &declared_names);
            for sec_name in self.recorded_sections.keys() {
                if !snapshot.pre_sections.contains(sec_name) && !file_env.contains(sec_name) {
                    file_env.set(sec_name.clone(), super::RuntimeValue::Str(sec_name.clone()));
                }
            }
            if let Some(use_items) = items {
                self.prune_unselected_import_graph(&snapshot, &file_env, use_items);
            }
            attach_module_lexical_scope(&mut file_env);
            if items.is_none() {
                self.loaded_virtual_modules.insert(key, file_env.clone());
            }
        }

        self.loading_virtual_stack.pop();
        self.virtual_dir_stack.pop();

        self.apply_module_import(Box::new(file_env), path_or_url, items, alias, loc, env);
        true
    }
}

#[cfg(test)]
mod tests {
    use alloc::collections::BTreeMap;

    use super::*;
    use crate::types::constants::SEVERITY_ERROR;

    #[test]
    fn virtual_nested_and_diamond_imports_compile_without_filesystem() {
        let mut files = BTreeMap::new();
        files.insert(
            String::from("lib/leitmotifs.tona"),
            String::from(
                "\
automix: off
motif = [C4 E4 G4 B4]
",
            ),
        );
        files.insert(
            String::from("movements/m1.tona"),
            String::from(
                "\
use \"../lib/leitmotifs.tona\"
lead = Saw()
lead > out
#m1 1bar { lead motif }
",
            ),
        );
        let main_src = "\
bpm: 120
use \"movements/m1.tona\"
";
        let res = crate::compile_with_virtual_files(main_src, &files);
        let errors: Vec<_> = res
            .diagnostics
            .iter()
            .filter(|d| d.severity == SEVERITY_ERROR)
            .collect();
        assert!(errors.is_empty(), "Unexpected errors: {errors:?}");
        let graph = res.graph.expect("compiled graph from virtual modules");
        assert!(
            !graph.events.is_empty(),
            "Expected scheduled events from virtual nested import"
        );
    }

    #[test]
    fn virtual_circular_import_reports_error_cleanly() {
        let mut files = BTreeMap::new();
        files.insert(String::from("a.tona"), String::from("use \"b.tona\"\n"));
        files.insert(String::from("b.tona"), String::from("use \"a.tona\"\n"));
        let res = crate::compile_with_virtual_files("use \"a.tona\"\n", &files);
        assert!(
            res.diagnostics
                .iter()
                .any(|d| d.message.contains("Circular module import")),
            "Expected circular import error, got: {:?}",
            res.diagnostics
        );
    }
}
