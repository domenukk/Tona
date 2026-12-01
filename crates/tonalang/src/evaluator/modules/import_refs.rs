//! Selective-import reference collector (`use { fn_name } from "lib.tona"`) and import root security tests.

use alloc::string::{String, ToString};

use hashbrown::{HashMap, HashSet};

use super::{Environment, RuntimeValue};
use crate::types::{AudioNodeConfig, Expression, Statement};

pub(super) struct ImportRefCollector<'a> {
    pub(super) file_env: &'a Environment,
    pub(super) all_nodes: &'a HashMap<String, AudioNodeConfig>,
    pub(super) recorded_sections: &'a HashMap<String, (f64, f64)>,
    pub(super) visited_bindings: HashSet<String>,
    pub(super) keep_nodes: &'a mut HashSet<String>,
    pub(super) keep_sections: &'a mut HashSet<String>,
}

impl ImportRefCollector<'_> {
    fn visit_ident(&mut self, id: &str) {
        if self.all_nodes.contains_key(id) {
            self.keep_nodes.insert(id.to_string());
        }
        if self.visited_bindings.insert(id.to_string())
            && let Some(bound) = self.file_env.get(id)
        {
            self.visit_value(bound);
        }
    }

    fn visit_section(&mut self, raw: &str) {
        let clean = raw.trim_start_matches(['#', ':']);
        if self.recorded_sections.contains_key(clean) {
            self.keep_sections.insert(clean.to_string());
        }
        self.visit_ident(clean);
    }

    pub(super) fn visit_value(&mut self, val: &RuntimeValue) {
        match val {
            RuntimeValue::NodeRef(id) => {
                self.keep_nodes.insert(id.clone());
            }
            RuntimeValue::ParamTarget { node_id, .. } => {
                self.keep_nodes.insert(node_id.clone());
            }
            RuntimeValue::Str(s) => {
                let clean = s.trim_start_matches(['#', ':']);
                if self.recorded_sections.contains_key(clean) {
                    self.keep_sections.insert(clean.to_string());
                }
            }
            RuntimeValue::Array(items) => {
                for item in items {
                    self.visit_value(item);
                }
            }
            RuntimeValue::Object(map) => {
                for v in map.values() {
                    self.visit_value(v);
                }
            }
            RuntimeValue::Module(sub) => {
                for v in sub.values().values() {
                    self.visit_value(v);
                }
            }
            RuntimeValue::Function { body, .. } => self.visit_stmts(body),
            RuntimeValue::SynthDefinition { params, body, .. } => {
                for (_, default_expr) in params {
                    if let Some(expr) = default_expr {
                        self.visit_expr(expr);
                    }
                }
                self.visit_stmts(body);
            }
            RuntimeValue::FxPreset { steps, .. } => {
                for step in steps {
                    for arg in &step.args {
                        self.visit_expr(arg);
                    }
                    for v in step.named_args.values() {
                        self.visit_expr(v);
                    }
                }
            }
            RuntimeValue::Lambda { body, .. } => {
                self.visit_expr(body);
            }
            RuntimeValue::Macro { body } => match body.as_ref() {
                crate::types::ast::MacroBody::Transform(expr) => self.visit_expr(expr),
                crate::types::ast::MacroBody::Block(stmts) => self.visit_stmts(stmts),
            },
            RuntimeValue::ParamLocked { base, params } => {
                self.visit_value(base);
                for v in params.values() {
                    self.visit_value(v);
                }
            }
            _ => {}
        }
    }

    fn visit_expr(&mut self, expr: &Expression) {
        match expr {
            Expression::Identifier { name, .. } => self.visit_ident(name.as_str()),
            Expression::SymbolTag { tag, .. } => {
                let clean = tag.trim_start_matches(['#', ':']);
                if self.recorded_sections.contains_key(clean) {
                    self.keep_sections.insert(clean.to_string());
                }
            }
            Expression::MemberAccess { object, .. }
            | Expression::UnaryExpression {
                argument: object, ..
            }
            | Expression::Lambda { body: object, .. }
            | Expression::Probabilistic { expr: object, .. } => self.visit_expr(object),
            Expression::ArrayLiteral { elements, .. } => {
                for el in elements {
                    self.visit_expr(el);
                }
            }
            Expression::ObjectLiteral { properties, .. } => {
                for v in properties.values() {
                    self.visit_expr(v);
                }
            }
            Expression::BinaryExpression { left, right, .. }
            | Expression::Rand {
                min: left,
                max: right,
                ..
            } => {
                self.visit_expr(left);
                self.visit_expr(right);
            }
            Expression::FunctionCall {
                callee,
                args,
                named_args,
                ..
            } => {
                self.visit_ident(callee);
                for a in args {
                    self.visit_expr(a);
                }
                if let Some(na) = named_args {
                    for v in na.values() {
                        self.visit_expr(v);
                    }
                }
            }
            Expression::MethodCall {
                object,
                args,
                named_args,
                ..
            } => {
                self.visit_expr(object);
                for a in args {
                    self.visit_expr(a);
                }
                if let Some(na) = named_args {
                    for v in na.values() {
                        self.visit_expr(v);
                    }
                }
            }
            Expression::Block { statements, .. } => self.visit_stmts(statements),
            Expression::Choose {
                choices, weights, ..
            } => {
                for c in choices {
                    self.visit_expr(c);
                }
                if let Some(ws) = weights {
                    for w in ws {
                        self.visit_expr(w);
                    }
                }
            }
            Expression::ParamLock { target, params, .. } => {
                self.visit_expr(target);
                for v in params.values() {
                    self.visit_expr(v);
                }
            }
            Expression::Sweep {
                from,
                to,
                dur,
                curve,
                ..
            } => {
                self.visit_expr(from);
                self.visit_expr(to);
                if let Some(d) = dur {
                    self.visit_expr(d);
                }
                if let Some(c) = curve {
                    self.visit_expr(c);
                }
            }
            _ => {}
        }
    }

    fn visit_stmts(&mut self, stmts: &[Statement]) {
        for stmt in stmts {
            match stmt {
                Statement::ExpressionStatement { expression, .. }
                | Statement::GlobalSetting {
                    value: expression, ..
                }
                | Statement::Harmony {
                    pattern: expression,
                    ..
                }
                | Statement::Return {
                    value: Some(expression),
                    ..
                } => self.visit_expr(expression),
                Statement::Declaration { init, config, .. } => {
                    if let Some(e) = init {
                        self.visit_expr(e);
                    }
                    if let Some(cfg) = config {
                        for v in cfg.values() {
                            self.visit_expr(v);
                        }
                    }
                }
                Statement::Assignment { target, value, .. } => {
                    self.visit_expr(target);
                    self.visit_expr(value);
                }
                Statement::PipeStatement {
                    source,
                    destination,
                    chain,
                    ..
                } => {
                    self.visit_expr(source);
                    self.visit_expr(destination);
                    for hop in chain {
                        self.visit_expr(&hop.source);
                        self.visit_expr(&hop.destination);
                    }
                }
                Statement::LoopStatement { duration, body, .. } => {
                    self.visit_expr(duration);
                    self.visit_stmts(body);
                }
                Statement::FunctionDef { body, .. }
                | Statement::ModuleDef { body, .. }
                | Statement::TestBlock { body, .. } => self.visit_stmts(body),
                Statement::SynthDef { params, body, .. } => {
                    for (_, default_expr) in params {
                        if let Some(expr) = default_expr {
                            self.visit_expr(expr);
                        }
                    }
                    self.visit_stmts(body);
                }
                Statement::Mix(mix_block) => {
                    for row in &mix_block.rows {
                        self.visit_ident(&row.target);
                        for send in row.sends() {
                            self.visit_ident(&send.bus);
                        }
                    }
                }
                Statement::Song(song_block) => {
                    for row in &song_block.rows {
                        match row {
                            crate::ast::SongRow::Section(s) => {
                                self.visit_section(&s.section_name);
                            }
                            crate::ast::SongRow::Track(t) => {
                                self.visit_ident(&t.track);
                                match &t.content {
                                    crate::ast::SongClipContent::SectionRef(sec) => {
                                        self.visit_section(sec);
                                    }
                                    crate::ast::SongClipContent::PatternOrFn(name) => {
                                        self.visit_ident(name);
                                    }
                                    crate::ast::SongClipContent::AudioFile(_)
                                    | crate::ast::SongClipContent::SceneTag(_)
                                    | crate::ast::SongClipContent::Rest => {}
                                }
                            }
                            crate::ast::SongRow::Rest(r) => self.visit_ident(&r.track),
                            crate::ast::SongRow::Automation(a) => {
                                if let Some(root_ident) = a.target.split('.').next() {
                                    self.visit_ident(root_ident);
                                }
                            }
                            crate::ast::SongRow::Marker(_) | crate::ast::SongRow::Loop(_) => {}
                        }
                    }
                }
                Statement::Live(live_block) => {
                    for row in &live_block.rows {
                        self.visit_section(&row.section);
                        if let crate::ast::FollowTarget::Section(ref target) = row.then {
                            self.visit_section(target);
                        }
                    }
                }
                Statement::MacroDef(macro_def) => {
                    self.visit_expr(&macro_def.initial_value);
                    for target in &macro_def.targets {
                        if let Some(root_ident) = target.path.split('.').next() {
                            self.visit_ident(root_ident);
                        }
                        self.visit_expr(&target.min);
                        self.visit_expr(&target.max);
                    }
                }
                Statement::PresetDef { params, body, .. } => {
                    for (_, default_expr) in params {
                        if let Some(expr) = default_expr {
                            self.visit_expr(expr);
                        }
                    }
                    match body {
                        crate::types::ast::PresetBody::Instrument(expr) => self.visit_expr(expr),
                        crate::types::ast::PresetBody::Fragment(steps) => {
                            for step in steps {
                                for arg in &step.args {
                                    self.visit_expr(arg);
                                }
                                for v in step.named_args.values() {
                                    self.visit_expr(v);
                                }
                            }
                        }
                    }
                }
                Statement::LegacyMacroDef { body, .. } => match body {
                    crate::types::ast::MacroBody::Transform(expr) => self.visit_expr(expr),
                    crate::types::ast::MacroBody::Block(stmts) => self.visit_stmts(stmts),
                },
                _ => {}
            }
        }
    }
}

#[cfg(all(test, feature = "std"))]
mod tests {
    use crate::{evaluator::Evaluator, lexer::Lexer, parser::Parser};

    #[cfg(unix)]
    #[test]
    fn empty_source_dir_stack_blocks_symlink_escaping_cwd() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let outside = tmp.path().join("outside_secret.tona");
        std::fs::write(&outside, "SECRET = 999hz\n").expect("write outside");
        let link = tmp.path().join("innocent.tona");
        std::os::unix::fs::symlink(&outside, &link).expect("create symlink");

        let eval = Evaluator::new();
        assert!(
            !eval.is_import_within_project_root("innocent.tona", &link),
            "empty source_dir_stack must canonicalize and block symlinks pointing outside CWD"
        );
    }

    #[test]
    fn directive_prescan_blocks_out_of_root_traversal_before_reading_file() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let proj = tmp.path().join("proj");
        std::fs::create_dir_all(&proj).expect("mkdir proj");
        std::fs::write(
            tmp.path().join("outside_secret.tona"),
            "automix: off\nmastering: #raw\n",
        )
        .expect("write outside secret");

        let src = "use \"../outside_secret.tona\"\nlead = Saw()\n#a 1bar { lead [C4:1bar] }\n";
        let tokens = Lexer::new(src).tokenize().expect("tokenize");
        let prog = Parser::new(tokens).parse();
        let mut eval = Evaluator::new();
        eval.source_dir_stack.push(proj);
        let graph = eval.compile(&prog);
        assert!(
            !eval.automix_off && !eval.mastering_raw,
            "directive pre-scan must not read out-of-root automix/mastering directives"
        );
        assert!(
            graph.nodes.values().any(|n| n.module_type == "MasterBus"),
            "out-of-root mastering: #raw must not disable MasterBus"
        );
    }
}
