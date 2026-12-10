//! First-class module definitions (`module Name { ... }`) and multi-file `use` imports.
//!
//! Provides isolated audio-node namespacing, relative path resolution, cycle detection,
//! diamond-import caching, and section exports (`Track Q.1`).

mod import_refs;
pub mod virtual_files;

use alloc::{
    boxed::Box,
    format,
    string::{String, ToString},
    vec::Vec,
};

use hashbrown::{HashMap, HashSet};
use import_refs::ImportRefCollector;

use super::{
    Environment, Evaluator, RuntimeValue, constants::SEVERITY_WARNING, kits,
    values::values_are_equal,
};
use crate::types::{
    AudioConnection, AudioNodeConfig, Diagnostic, Expression, ScheduledEvent, SourceLocation,
    Statement, UseItem,
    constants::{SEVERITY_ERROR, is_terminal_node},
};

/// Snapshot of evaluator and environment state taken immediately before evaluating
/// an inline `module` block or an aliased `.tona` file import.
pub(crate) struct ModuleScopeSnapshot {
    pre_nodes: HashMap<String, AudioNodeConfig>,
    pre_routed: HashSet<String>,
    pre_connections: Vec<AudioConnection>,
    pre_events: Vec<ScheduledEvent>,
    pre_sections: HashSet<String>,
    pre_recorded_sections: HashMap<String, (f64, f64)>,
    pre_section_time_scales: HashMap<String, f64>,
    pre_section_bodies: HashMap<String, Expression>,
    inherited_values: HashMap<String, RuntimeValue>,
}

/// Indices of `current` items that are not in `before` (multiset difference, order-preserving).
///
/// Module bodies can both append to and `retain` (remove from) the evaluator's connection and
/// event lists, so the items a module added are identified by content, not by a length index.
fn indices_added_since<T: PartialEq>(before: &[T], current: &[T]) -> Vec<usize> {
    let mut matched_before = alloc::vec![false; before.len()];
    current
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let pre_existing = before
                .iter()
                .zip(matched_before.iter_mut())
                .find(|(old, matched)| !**matched && *old == item);
            match pre_existing {
                Some((_, matched)) => {
                    *matched = true;
                    None
                }
                None => Some(index),
            }
        })
        .collect()
}

impl Evaluator {
    pub(crate) fn capture_module_snapshot(&self, env: &Environment) -> ModuleScopeSnapshot {
        ModuleScopeSnapshot {
            pre_nodes: self.nodes.clone(),
            pre_routed: self.explicitly_routed_sources.clone(),
            pre_connections: self.connections.clone(),
            pre_events: self.events.clone(),
            pre_sections: self.recorded_sections.keys().cloned().collect(),
            pre_recorded_sections: self.recorded_sections.clone(),
            pre_section_time_scales: self.section_time_scales.clone(),
            pre_section_bodies: self.section_bodies.clone(),
            inherited_values: env.values().clone(),
        }
    }

    /// Evaluates an inline `module Name { <statements> }` declaration with isolated
    /// audio-graph node namespacing (`Name__<node>`) and exported section bindings.
    pub(crate) fn eval_module_def(
        &mut self,
        name: &str,
        body: &[Statement],
        env: &mut Environment,
    ) {
        let snapshot = self.capture_module_snapshot(env);
        let declared_names = collect_module_bound_names(body);

        let mut module_env = env.clone();
        for child_stmt in body {
            self.eval_statement(child_stmt, &mut module_env);
        }

        self.namespace_module_scope(name, &snapshot, &declared_names, &mut module_env);
        attach_module_lexical_scope(&mut module_env);

        env.set(name.to_string(), RuntimeValue::Module(Box::new(module_env)));
    }

    /// Namespaces newly provisioned or redeclared module-local audio nodes and sections under
    /// `mod_prefix` so multiple movement modules can declare identically named synths (`lead`,
    /// `kick`, `bass`) without colliding in the global audio graph, while preserving shared
    /// buses (`out`, etc.) and restoring any shadowed default-toolkit nodes in the outer scope.
    pub(crate) fn namespace_module_scope(
        &mut self,
        mod_prefix: &str,
        snapshot: &ModuleScopeSnapshot,
        declared_names: &HashSet<String>,
        module_env: &mut Environment,
    ) {
        let mut touched_node_ids: HashSet<String> = HashSet::new();
        for (id, cfg) in &self.nodes {
            if is_terminal_node(id) || (snapshot.pre_nodes.contains_key(id) && id.contains("__")) {
                continue;
            }
            match snapshot.pre_nodes.get(id) {
                None => {
                    touched_node_ids.insert(id.clone());
                }
                Some(old_cfg) => {
                    if old_cfg.module_type != cfg.module_type || old_cfg.params != cfg.params {
                        touched_node_ids.insert(id.clone());
                    }
                }
            }
        }
        let is_preserved_outer_node =
            |id: &str, nodes: &HashMap<String, AudioNodeConfig>| -> bool {
                if is_terminal_node(id) {
                    return true;
                }
                let Some(old_cfg) = snapshot.pre_nodes.get(id) else {
                    return false;
                };
                if id.contains("__") {
                    return true;
                }
                let unchanged = nodes.get(id).is_some_and(|cur| {
                    cur.module_type == old_cfg.module_type && cur.params == old_cfg.params
                });
                unchanged && !super::constants::STANDARD_ENVIRONMENT_NODES.contains(&id)
            };

        let added_connections = indices_added_since(&snapshot.pre_connections, &self.connections);
        let added_events = indices_added_since(&snapshot.pre_events, &self.events);
        for conn in added_connections
            .iter()
            .map(|&index| &self.connections[index])
        {
            if !is_preserved_outer_node(&conn.source_id, &self.nodes) {
                touched_node_ids.insert(conn.source_id.clone());
            }
            if !is_preserved_outer_node(&conn.target_id, &self.nodes) {
                touched_node_ids.insert(conn.target_id.clone());
            }
        }
        for ev in added_events.iter().map(|&index| &self.events[index]) {
            if !is_preserved_outer_node(&ev.target_id, &self.nodes) {
                touched_node_ids.insert(ev.target_id.clone());
            }
        }

        if !touched_node_ids.is_empty() {
            let mut rename_map: HashMap<String, String> =
                HashMap::with_capacity(touched_node_ids.len());
            for old_id in touched_node_ids {
                let prefixed_id = format!("{mod_prefix}__{old_id}");
                if let Some(mut cfg) = self.nodes.remove(&old_id) {
                    cfg.id.clone_from(&prefixed_id);
                    self.nodes.insert(prefixed_id.clone(), cfg);
                }
                if let Some(prev_cfg) = snapshot.pre_nodes.get(&old_id) {
                    self.nodes.insert(old_id.clone(), prev_cfg.clone());
                }
                if self.explicitly_routed_sources.contains(&old_id) {
                    self.explicitly_routed_sources.insert(prefixed_id.clone());
                    if !snapshot.pre_routed.contains(&old_id) {
                        self.explicitly_routed_sources.remove(&old_id);
                    }
                }
                rename_map.insert(old_id, prefixed_id);
            }

            for &index in &added_connections {
                let conn = &mut self.connections[index];
                if let Some(new_src) = rename_map.get(&conn.source_id) {
                    conn.source_id.clone_from(new_src);
                }
                if let Some(new_tgt) = rename_map.get(&conn.target_id) {
                    conn.target_id.clone_from(new_tgt);
                }
            }

            for &index in &added_events {
                let ev = &mut self.events[index];
                if let Some(new_tgt) = rename_map.get(&ev.target_id) {
                    ev.target_id.clone_from(new_tgt);
                }
            }

            rewrite_env_node_refs(module_env, &rename_map);
            for (old_id, prefixed_id) in &rename_map {
                if !matches!(
                    module_env.get(old_id),
                    Some(RuntimeValue::NodeRef(existing)) if existing == prefixed_id
                ) {
                    module_env.set(old_id.clone(), RuntimeValue::NodeRef(prefixed_id.clone()));
                }
            }
        }

        strip_unmodified_inherited_bindings(module_env, snapshot, declared_names);
        self.namespace_module_sections(mod_prefix, snapshot, &added_events, module_env);
    }

    fn namespace_module_sections(
        &mut self,
        mod_prefix: &str,
        snapshot: &ModuleScopeSnapshot,
        added_events: &[usize],
        module_env: &mut Environment,
    ) {
        let new_sections: Vec<(String, (f64, f64))> = self
            .recorded_sections
            .iter()
            .filter(|(sec, _)| !snapshot.pre_sections.contains(*sec))
            .map(|(sec, &(start, dur))| (sec.clone(), (start, dur)))
            .collect();

        let mut sec_rename_map: HashMap<String, String> =
            HashMap::with_capacity(new_sections.len());
        let mut sec_origin_rename_map: HashMap<String, String> =
            HashMap::with_capacity(new_sections.len());
        for (sec_name, bounds) in new_sections {
            let prefixed_sec = format!("{mod_prefix}__{sec_name}");
            self.recorded_sections.remove(&sec_name);
            self.recorded_sections.insert(prefixed_sec.clone(), bounds);
            if let Some(time_scale) = self.section_time_scales.remove(&sec_name) {
                self.section_time_scales
                    .insert(prefixed_sec.clone(), time_scale);
            }
            if let Some(body_expr) = self.section_bodies.remove(&sec_name) {
                self.section_bodies.insert(prefixed_sec.clone(), body_expr);
            }
            sec_origin_rename_map.insert(
                sec_name.trim_start_matches(['#', ':']).to_ascii_lowercase(),
                prefixed_sec.to_ascii_lowercase(),
            );
            sec_rename_map.insert(sec_name.clone(), prefixed_sec.clone());
            if !module_env.contains(&sec_name) {
                module_env.set(sec_name, RuntimeValue::Str(prefixed_sec));
            }
        }
        if !sec_rename_map.is_empty() {
            rewrite_nested_module_sections(module_env, &sec_rename_map);
            for &ev_idx in added_events {
                let Some(ev) = self.events.get_mut(ev_idx) else {
                    continue;
                };
                if let Some(orig) = ev
                    .params
                    .get(crate::evaluator::PARAM_SECTION_ORIGIN)
                    .and_then(serde_json::Value::as_str)
                {
                    let orig_low = orig.trim_start_matches(['#', ':']).to_ascii_lowercase();
                    if let Some(prefixed_low) = sec_origin_rename_map.get(&orig_low) {
                        ev.params.insert(
                            crate::evaluator::PARAM_SECTION_ORIGIN.to_string(),
                            serde_json::Value::String(prefixed_low.clone()),
                        );
                    }
                }
            }
        }
    }

    /// Evaluates a `use` import statement (in-memory module, kit preset, or `.tona` file path).
    pub(crate) fn eval_use_statement(
        &mut self,
        source: &Expression,
        items: Option<&[UseItem]>,
        alias: Option<&str>,
        loc: &SourceLocation,
        env: &mut Environment,
    ) {
        if !matches!(
            source,
            Expression::StringLiteral { .. } | Expression::SymbolTag { .. }
        ) {
            let mod_val = self.eval_expression(source, env);
            if let RuntimeValue::Module(mod_env) = mod_val {
                let mod_name = match source {
                    Expression::Identifier { name, .. } => name.to_string(),
                    Expression::MemberAccess { property, .. } => property.clone(),
                    _ => "module".to_string(),
                };
                self.apply_module_import(mod_env, &mod_name, items, alias, loc, env);
                return;
            }
        }

        match source {
            Expression::Identifier { name: mod_name, .. } => {
                if !self.try_expand_kit_macro(mod_name, env) {
                    kits::apply_kit_preset(mod_name, &mut self.nodes, &mut self.connections);
                }
            }
            Expression::SymbolTag { tag, .. } => {
                let clean = tag.trim_start_matches('#').trim_start_matches(':');
                if !self.try_expand_kit_macro(clean, env) {
                    let resolved = env.resolve_symbol(clean);
                    kits::apply_kit_preset(resolved, &mut self.nodes, &mut self.connections);
                }
            }
            Expression::StringLiteral {
                value: path_or_url, ..
            } => {
                if let Some(rel_std) = path_or_url.strip_prefix("stdlib/") {
                    let exact_or_group_match = crate::stdlib::units().iter().any(|u| {
                        u.path == rel_std
                            || (!rel_std.contains('/') && u.group.dir_name() == rel_std)
                    });
                    if !exact_or_group_match {
                        self.diagnostics.push(Diagnostic::new(
                            format!("Unknown stdlib import '{path_or_url}': file not found in embedded stdlib"),
                            loc.line.max(1),
                            loc.column.max(1),
                            SEVERITY_ERROR,
                        ));
                    }
                } else if !self.try_eval_virtual_use_file(path_or_url, items, alias, loc, env) {
                    #[cfg(feature = "std")]
                    {
                        self.eval_use_file(path_or_url, items, alias, loc, env);
                    }
                    #[cfg(not(feature = "std"))]
                    {
                        self.diagnostics.push(Diagnostic::new(
                            format!(
                                "Cannot resolve file import '{path_or_url}' in no_std build without filesystem access"
                            ),
                            loc.line.max(1),
                            loc.column.max(1),
                            SEVERITY_ERROR,
                        ));
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) fn apply_module_import(
        &mut self,
        mod_env: Box<Environment>,
        mod_name: &str,
        items: Option<&[UseItem]>,
        alias: Option<&str>,
        loc: &SourceLocation,
        env: &mut Environment,
    ) {
        if let Some(a) = alias {
            for (kit_name, voices) in mod_env.scoped_kits() {
                if !kit_name.contains('.') {
                    for voice_node_id in voices.values() {
                        if let Some(voice_val) = mod_env.get(voice_node_id) {
                            env.set(voice_node_id.clone(), voice_val.clone());
                        }
                    }
                    env.register_scoped_kit(format!("{a}.{kit_name}"), voices.clone());
                }
            }
            env.set(a.to_string(), RuntimeValue::Module(mod_env));
        } else if let Some(use_items) = items {
            for item in use_items {
                if !mod_env.contains(&item.name) {
                    self.diagnostics.push(Diagnostic::new(
                        format!("Symbol '{}' not found in module '{}'", item.name, mod_name),
                        loc.line,
                        loc.column,
                        SEVERITY_WARNING,
                    ));
                }
            }
            env.import_selected(&mod_env, use_items);
        } else {
            env.import_all(&mod_env);
        }
    }

    #[cfg(feature = "std")]
    pub(crate) fn resolve_import_path(&self, raw_path: &str) -> std::path::PathBuf {
        const MAX_ANCESTOR_IMPORT_DEPTH: usize = 3;
        let candidate = std::path::Path::new(raw_path);
        if candidate.is_absolute() {
            return candidate.to_path_buf();
        }
        for dir in self.source_dir_stack.iter().rev() {
            let rel = dir.join(candidate);
            if rel.exists() {
                return rel;
            }
            let mut anc_opt = dir.parent();
            for _ in 0..MAX_ANCESTOR_IMPORT_DEPTH {
                let Some(anc) = anc_opt else {
                    break;
                };
                let anc_rel = anc.join(candidate);
                if anc_rel.exists() {
                    return anc_rel;
                }
                let anc_examples = anc.join(EXAMPLES_DIR_NAME).join(candidate);
                if anc_examples.exists() {
                    return anc_examples;
                }
                anc_opt = anc.parent();
            }
        }
        if candidate.exists() {
            return candidate.to_path_buf();
        }
        let examples_rel = std::path::Path::new(EXAMPLES_DIR_NAME).join(candidate);
        if examples_rel.exists() {
            return examples_rel;
        }
        let workspace_rel = std::path::Path::new("../..").join(candidate);
        if workspace_rel.exists() {
            return workspace_rel;
        }
        let workspace_examples_rel = std::path::Path::new("../../examples").join(candidate);
        if workspace_examples_rel.exists() {
            return workspace_examples_rel;
        }
        if let Some(parent_dir) = self.source_dir_stack.last() {
            return parent_dir.join(candidate);
        }
        candidate.to_path_buf()
    }

    #[cfg(feature = "std")]
    pub(crate) fn is_import_within_project_root(
        &self,
        raw_path: &str,
        resolved: &std::path::Path,
    ) -> bool {
        let raw_p = std::path::Path::new(raw_path);
        if let Some(root_dir) = self.source_dir_stack.first() {
            let canon_root = canonicalize_or_lexical(root_dir);
            let effective_root = find_enclosing_examples_root(&canon_root).unwrap_or(canon_root);
            let canon_target = canonicalize_or_lexical(resolved);
            return canon_target.starts_with(&effective_root);
        }
        if raw_p.is_absolute() {
            return false;
        }
        let cwd = match std::env::current_dir() {
            Ok(dir) => dir,
            Err(err) => {
                tracing::warn!(error = %err, "Unable to determine current working directory for import check");
                return false;
            }
        };
        let canon_cwd = canonicalize_or_lexical(&cwd);
        let target_abs = if resolved.is_absolute() {
            resolved.to_path_buf()
        } else {
            cwd.join(resolved)
        };
        let canon_target = canonicalize_or_lexical(&target_abs);
        if canon_target.starts_with(&canon_cwd) {
            return true;
        }
        let raw_escapes_parent = raw_p
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir));
        !raw_escapes_parent
            && find_matching_workspace_examples_root(&canon_cwd, &canon_target).is_some()
    }

    #[cfg(feature = "std")]
    fn eval_use_file(
        &mut self,
        path_or_url: &str,
        items: Option<&[UseItem]>,
        alias: Option<&str>,
        loc: &SourceLocation,
        env: &mut Environment,
    ) {
        let resolved = self.resolve_import_path(path_or_url);
        if !self.is_import_within_project_root(path_or_url, &resolved) {
            self.diagnostics.push(Diagnostic::new(
                format!(
                    "Import path '{path_or_url}' escapes the project root directory and is blocked"
                ),
                loc.line.max(1),
                loc.column.max(1),
                SEVERITY_ERROR,
            ));
            return;
        }
        let canon_path = std::fs::canonicalize(&resolved).unwrap_or_else(|err| {
            tracing::debug!(path = %resolved.display(), error = %err, "Failed canonicalizing import path; using unresolved path");
            resolved.clone()
        });

        if self.loading_file_stack.contains(&canon_path) {
            self.diagnostics.push(Diagnostic::new(
                format!("Circular module import detected for '{path_or_url}'"),
                loc.line,
                loc.column,
                SEVERITY_ERROR,
            ));
            return;
        }

        if alias.is_none()
            && items.is_none()
            && let Some(cached_env) = self.loaded_file_modules.get(&canon_path).cloned()
        {
            self.apply_module_import(Box::new(cached_env), path_or_url, items, alias, loc, env);
            return;
        }

        let source_code = match std::fs::read_to_string(&canon_path) {
            Ok(code) => code,
            Err(err) => {
                self.diagnostics.push(Diagnostic::new(
                    format!("Failed to import module '{path_or_url}': {err}"),
                    loc.line,
                    loc.column,
                    SEVERITY_ERROR,
                ));
                return;
            }
        };

        let tokens = match crate::lexer::Lexer::new(&source_code).tokenize() {
            Ok(toks) => toks,
            Err(lex_err) => {
                self.diagnostics.push(Diagnostic::new(
                    format!("Lexer error in imported module '{path_or_url}': {lex_err}"),
                    loc.line,
                    loc.column,
                    SEVERITY_ERROR,
                ));
                return;
            }
        };

        let mut parser = crate::parser::Parser::new(tokens);
        let prog = parser.parse();
        let parsed_scoped_kits = parser.take_scoped_kits();
        for diag in parser.diagnostics {
            self.diagnostics.push(diag);
        }

        let mut pushed_root = false;
        if self.source_dir_stack.is_empty() {
            match std::env::current_dir() {
                Ok(cwd) => {
                    let canon_cwd = canonicalize_or_lexical(&cwd);
                    let anchor_root = if canon_path.starts_with(&canon_cwd) {
                        canon_cwd
                    } else if let Some(examples_root) =
                        find_matching_workspace_examples_root(&canon_cwd, &canon_path)
                    {
                        examples_root
                    } else {
                        canon_cwd
                    };
                    self.source_dir_stack.push(anchor_root);
                    pushed_root = true;
                }
                Err(err) => {
                    tracing::warn!(
                        error = %err,
                        "Unable to determine cwd when anchoring import root"
                    );
                }
            }
        }
        let pushed_dir = canon_path.parent().map(std::path::Path::to_path_buf);
        if let Some(dir) = pushed_dir.clone() {
            self.source_dir_stack.push(dir);
        }
        self.loading_file_stack.push(canon_path.clone());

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
                    file_env.set(sec_name.clone(), RuntimeValue::Str(sec_name.clone()));
                }
            }
            if let Some(use_items) = items {
                self.prune_unselected_import_graph(&snapshot, &file_env, use_items);
            }
            attach_module_lexical_scope(&mut file_env);
            if items.is_none() {
                self.loaded_file_modules
                    .insert(canon_path, file_env.clone());
            }
        }

        self.loading_file_stack.pop();
        if pushed_dir.is_some() {
            self.source_dir_stack.pop();
        }
        if pushed_root {
            self.source_dir_stack.pop();
        }

        self.apply_module_import(Box::new(file_env), path_or_url, items, alias, loc, env);
    }

    pub(super) fn prune_unselected_import_graph(
        &mut self,
        snapshot: &ModuleScopeSnapshot,
        file_env: &Environment,
        use_items: &[UseItem],
    ) {
        let mut keep_nodes: HashSet<String> = HashSet::new();
        let mut keep_sections: HashSet<String> = HashSet::new();

        let mut collector = ImportRefCollector {
            file_env,
            all_nodes: &self.nodes,
            recorded_sections: &self.recorded_sections,
            visited_bindings: HashSet::new(),
            keep_nodes: &mut keep_nodes,
            keep_sections: &mut keep_sections,
        };
        for item in use_items {
            let clean = item.name.trim_start_matches(['#', ':']);
            if self.recorded_sections.contains_key(clean) {
                collector.keep_sections.insert(clean.to_string());
            }
            if let Some(val) = file_env.get(&item.name).or_else(|| file_env.get(clean)) {
                collector.visit_value(val);
            }
            if self.nodes.contains_key(clean) {
                collector.keep_nodes.insert(clean.to_string());
            }
        }

        // Expand `keep_nodes` with any nodes triggered inside kept sections.
        let added_events_idx = indices_added_since(&snapshot.pre_events, &self.events);
        for &ev_idx in &added_events_idx {
            if let Some(ev) = self.events.get(ev_idx)
                && let Some(orig) = ev
                    .params
                    .get(crate::evaluator::PARAM_SECTION_ORIGIN)
                    .and_then(serde_json::Value::as_str)
            {
                let orig_clean = orig.trim_start_matches(['#', ':']);
                if keep_sections
                    .iter()
                    .any(|s| s.eq_ignore_ascii_case(orig_clean))
                {
                    keep_nodes.insert(ev.target_id.clone());
                }
            }
        }

        // Transitive closure across connections added by the imported file (preserving chains/modulators
        // attached to selected tracks while excluding terminal buses so unrelated tracks aren't pulled in).
        let added_conns_idx = indices_added_since(&snapshot.pre_connections, &self.connections);
        let mut changed = true;
        while changed {
            changed = false;
            for &c_idx in &added_conns_idx {
                let Some(c) = self.connections.get(c_idx) else {
                    continue;
                };
                if is_terminal_node(&c.source_id) || is_terminal_node(&c.target_id) {
                    continue;
                }
                if keep_nodes.contains(&c.source_id) && keep_nodes.insert(c.target_id.clone()) {
                    changed = true;
                }
                if keep_nodes.contains(&c.target_id) && keep_nodes.insert(c.source_id.clone()) {
                    changed = true;
                }
            }
        }

        let unselected_nodes: HashSet<String> = self
            .nodes
            .keys()
            .filter(|id| !is_terminal_node(id) && !keep_nodes.contains(id.as_str()))
            .cloned()
            .collect();

        for node_id in &unselected_nodes {
            if let Some(prev_cfg) = snapshot.pre_nodes.get(node_id) {
                self.nodes.insert(node_id.clone(), prev_cfg.clone());
                if snapshot.pre_routed.contains(node_id) {
                    self.explicitly_routed_sources.insert(node_id.clone());
                } else {
                    self.explicitly_routed_sources.remove(node_id);
                }
            } else {
                self.nodes.remove(node_id);
                self.explicitly_routed_sources.remove(node_id);
            }
        }

        let unselected_sections: HashSet<String> = self
            .recorded_sections
            .keys()
            .filter(|sec| {
                !keep_sections
                    .iter()
                    .any(|k| k.eq_ignore_ascii_case(sec.as_str()))
            })
            .cloned()
            .collect();

        for sec in &unselected_sections {
            if let Some(&prev_bounds) = snapshot.pre_recorded_sections.get(sec) {
                self.recorded_sections.insert(sec.clone(), prev_bounds);
                if let Some(&prev_scale) = snapshot.pre_section_time_scales.get(sec) {
                    self.section_time_scales.insert(sec.clone(), prev_scale);
                } else {
                    self.section_time_scales.remove(sec);
                }
                if let Some(prev_body) = snapshot.pre_section_bodies.get(sec) {
                    self.section_bodies.insert(sec.clone(), prev_body.clone());
                } else {
                    self.section_bodies.remove(sec);
                }
            } else {
                self.recorded_sections.remove(sec);
                self.section_time_scales.remove(sec);
                self.section_bodies.remove(sec);
            }
        }

        if !unselected_nodes.is_empty() {
            let added_conn_set: HashSet<usize> = added_conns_idx.into_iter().collect();
            let mut idx = 0usize;
            self.connections.retain(|c| {
                let keep = !added_conn_set.contains(&idx)
                    || (!unselected_nodes.contains(&c.source_id)
                        && !unselected_nodes.contains(&c.target_id));
                idx += 1;
                keep
            });
        }

        if !unselected_nodes.is_empty() || !unselected_sections.is_empty() {
            let added_ev_set: HashSet<usize> = added_events_idx.into_iter().collect();
            let mut idx = 0usize;
            self.events.retain(|ev| {
                let keep = if !added_ev_set.contains(&idx) {
                    true
                } else if unselected_nodes.contains(&ev.target_id) {
                    false
                } else if let Some(orig) = ev
                    .params
                    .get(crate::evaluator::PARAM_SECTION_ORIGIN)
                    .and_then(serde_json::Value::as_str)
                {
                    let orig_clean = orig.trim_start_matches(['#', ':']);
                    !unselected_sections
                        .iter()
                        .any(|d| d.eq_ignore_ascii_case(orig_clean))
                } else {
                    true
                };
                idx += 1;
                keep
            });
        }
    }
}

#[cfg(feature = "std")]
const EXAMPLES_DIR_NAME: &str = "examples";
#[cfg(feature = "std")]
const WORKSPACE_MANIFEST_NAME: &str = "Cargo.toml";
#[cfg(feature = "std")]
const MAX_EXAMPLES_ROOT_DEPTH: usize = 3;
#[cfg(feature = "std")]
const MAX_WORKSPACE_ROOT_DEPTH: usize = 2;

#[cfg(feature = "std")]
#[must_use]
fn canonicalize_or_lexical(path: &std::path::Path) -> std::path::PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|err| {
        tracing::debug!(path = %path.display(), error = %err, "Using lexical path fallback");
        normalize_lexical_path(path)
    })
}

/// If `canon_dir` lies inside a workspace `examples/` tree (i.e. an ancestor directory named
/// `examples` whose parent contains `Cargo.toml`), returns that `examples/` root so multi-file
/// example sub-trees (e.g. `examples/prometheus_lattice/movements/*.tona` importing
/// `../lib/leitmotifs.tona`) remain sandboxed to `examples/` without leaking outside it.
#[cfg(feature = "std")]
#[must_use]
fn find_enclosing_examples_root(canon_dir: &std::path::Path) -> Option<std::path::PathBuf> {
    let mut cur = Some(canon_dir);
    for _ in 0..=MAX_EXAMPLES_ROOT_DEPTH {
        let dir = cur?;
        if dir
            .file_name()
            .is_some_and(|name| name == EXAMPLES_DIR_NAME)
            && dir
                .parent()
                .is_some_and(|parent| parent.join(WORKSPACE_MANIFEST_NAME).is_file())
        {
            return Some(dir.to_path_buf());
        }
        cur = dir.parent();
    }
    None
}

/// Returns the canonicalized workspace `examples/` directory containing `canon_target` that is
/// reachable from `canon_cwd` (either directly under `canon_cwd` or up to two workspace levels
/// above a member crate such as `crates/tonalang`).
#[cfg(feature = "std")]
#[must_use]
fn find_matching_workspace_examples_root(
    canon_cwd: &std::path::Path,
    canon_target: &std::path::Path,
) -> Option<std::path::PathBuf> {
    let mut cur = Some(canon_cwd);
    for _ in 0..=MAX_WORKSPACE_ROOT_DEPTH {
        let dir = cur?;
        let examples_dir = dir.join(EXAMPLES_DIR_NAME);
        if dir.join(WORKSPACE_MANIFEST_NAME).is_file() && examples_dir.is_dir() {
            let canon_examples = canonicalize_or_lexical(&examples_dir);
            if canon_target.starts_with(&canon_examples) {
                return Some(canon_examples);
            }
        }
        cur = dir.parent();
    }
    None
}

#[cfg(feature = "std")]
#[must_use]
fn normalize_lexical_path(path: &std::path::Path) -> std::path::PathBuf {
    use std::path::Component;
    let mut out = std::path::PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Prefix(p) => out.push(p.as_os_str()),
            Component::RootDir => out.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(comp.as_os_str());
                }
            }
            Component::Normal(seg) => out.push(seg),
        }
    }
    out
}

#[must_use]
pub(super) fn collect_module_bound_names(stmts: &[Statement]) -> HashSet<String> {
    let mut names = HashSet::new();
    for stmt in stmts {
        match stmt {
            Statement::Declaration { name, .. }
            | Statement::FunctionDef { name, .. }
            | Statement::SynthDef { name, .. }
            | Statement::PresetDef { name, .. }
            | Statement::LegacyMacroDef { name, .. }
            | Statement::ModuleDef { name, .. } => {
                names.insert(name.clone());
            }
            Statement::MacroDef(m) => {
                names.insert(m.name.clone());
            }
            Statement::Assignment {
                target: Expression::Identifier { name, .. },
                ..
            } => {
                names.insert(name.to_string());
            }
            Statement::Use { alias, items, .. } => {
                if let Some(a) = alias {
                    names.insert(a.clone());
                } else if let Some(use_items) = items {
                    for item in use_items {
                        let local = item.alias.as_deref().unwrap_or(&item.name);
                        names.insert(local.to_string());
                    }
                }
            }
            _ => {}
        }
    }
    names
}

#[must_use]
fn is_same_inherited_binding(old_v: &RuntimeValue, v: &RuntimeValue) -> bool {
    match (old_v, v) {
        (
            RuntimeValue::SynthDefinition {
                name: n1,
                params: p1,
                body: b1,
                lexical_env: l1,
            },
            RuntimeValue::SynthDefinition {
                name: n2,
                params: p2,
                body: b2,
                lexical_env: l2,
            },
        ) => {
            if let (Some(a1), Some(a2)) = (l1, l2)
                && alloc::rc::Rc::ptr_eq(a1, a2)
                && n1 == n2
            {
                return true;
            }
            n1 == n2 && p1 == p2 && b1 == b2
        }
        (
            RuntimeValue::Function {
                params: p1,
                body: b1,
                lexical_env: l1,
            },
            RuntimeValue::Function {
                params: p2,
                body: b2,
                lexical_env: l2,
            },
        ) => {
            if let (Some(a1), Some(a2)) = (l1, l2)
                && alloc::rc::Rc::ptr_eq(a1, a2)
            {
                return true;
            }
            p1 == p2 && b1 == b2
        }
        (
            RuntimeValue::Lambda {
                params: p1,
                body: b1,
                ..
            },
            RuntimeValue::Lambda {
                params: p2,
                body: b2,
                ..
            },
        ) => p1 == p2 && b1 == b2,
        (
            RuntimeValue::FxPreset {
                name: n1,
                steps: s1,
            },
            RuntimeValue::FxPreset {
                name: n2,
                steps: s2,
            },
        ) => n1 == n2 && s1 == s2,
        (RuntimeValue::Macro { body: b1 }, RuntimeValue::Macro { body: b2 }) => b1 == b2,
        (RuntimeValue::Module(m1), RuntimeValue::Module(m2)) => {
            m1.values().len() == m2.values().len()
                && m1.values().iter().all(|(k, v1)| {
                    m2.get(k)
                        .is_some_and(|v2| is_same_inherited_binding(v1, v2))
                })
        }
        _ => values_are_equal(old_v, v),
    }
}

pub(super) fn strip_unmodified_inherited_bindings(
    mod_env: &mut Environment,
    snapshot: &ModuleScopeSnapshot,
    declared_names: &HashSet<String>,
) {
    mod_env.values_mut().retain(|k, v| {
        declared_names.contains(k)
            || snapshot
                .inherited_values
                .get(k)
                .is_none_or(|old_v| !is_same_inherited_binding(old_v, v))
    });
}

pub(super) fn attach_module_lexical_scope(mod_env: &mut Environment) {
    const LEXICAL_ENRICH_PASSES: usize = 2;
    for _ in 0..LEXICAL_ENRICH_PASSES {
        let own_exports: Vec<(String, RuntimeValue)> = mod_env
            .values()
            .iter()
            .filter(|(k, _)| !k.starts_with("__"))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        if own_exports.is_empty() {
            return;
        }
        for val in mod_env.values_mut().values_mut() {
            match val {
                RuntimeValue::SynthDefinition { lexical_env, .. }
                | RuntimeValue::Function { lexical_env, .. } => {
                    let mut merged = match lexical_env.as_deref() {
                        Some(existing) => existing.clone(),
                        None => Environment::new(),
                    };
                    for (k, v) in &own_exports {
                        merged.set(k.clone(), v.clone());
                    }
                    *lexical_env = Some(alloc::rc::Rc::new(merged));
                }
                RuntimeValue::Lambda { env, .. } => {
                    for (k, v) in &own_exports {
                        env.set(k.clone(), v.clone());
                    }
                }
                _ => {}
            }
        }
    }
}

fn rewrite_runtime_value_node_refs(val: &mut RuntimeValue, rename_map: &HashMap<String, String>) {
    match val {
        RuntimeValue::NodeRef(id) => {
            if let Some(new_id) = rename_map.get(id) {
                id.clone_from(new_id);
            }
        }
        RuntimeValue::ParamTarget { node_id, .. } => {
            if let Some(new_id) = rename_map.get(node_id) {
                node_id.clone_from(new_id);
            }
        }
        RuntimeValue::Array(items) => {
            for item in items {
                rewrite_runtime_value_node_refs(item, rename_map);
            }
        }
        RuntimeValue::Object(map) => {
            for entry in map.values_mut() {
                rewrite_runtime_value_node_refs(entry, rename_map);
            }
        }
        RuntimeValue::Module(sub_env) => {
            rewrite_env_node_refs(sub_env, rename_map);
        }
        RuntimeValue::Lambda { env, .. } => {
            rewrite_env_node_refs(env, rename_map);
        }
        _ => {}
    }
}

fn rewrite_env_node_refs(env: &mut Environment, rename_map: &HashMap<String, String>) {
    let mut extra_prefixed_keys = Vec::new();
    for (key, val) in env.values_mut() {
        rewrite_runtime_value_node_refs(val, rename_map);
        if let Some(prefixed_id) = rename_map.get(key) {
            extra_prefixed_keys.push(prefixed_id.clone());
        }
    }
    for prefixed_id in extra_prefixed_keys {
        if !env.contains(&prefixed_id) {
            env.set(prefixed_id.clone(), RuntimeValue::NodeRef(prefixed_id));
        }
    }
}

fn rewrite_nested_module_sections(env: &mut Environment, sec_rename_map: &HashMap<String, String>) {
    for val in env.values_mut().values_mut() {
        if let RuntimeValue::Module(sub_env) = val {
            for sub_val in sub_env.values_mut().values_mut() {
                if let RuntimeValue::Str(sec_id) = sub_val
                    && let Some(new_sec) = sec_rename_map.get(sec_id)
                {
                    sec_id.clone_from(new_sec);
                }
            }
            rewrite_nested_module_sections(sub_env, sec_rename_map);
        }
    }
}
