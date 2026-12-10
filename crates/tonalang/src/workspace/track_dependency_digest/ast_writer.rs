//! Canonical location-independent structural byte writer for AST nodes.
//!
//! Serializes every semantic field of `Statement`, `Expression`, `SongRow`, `LiveBlock`, and
//! `MacroDef` while ignoring `SourceLocation` and byte `span` so comments, blank lines, and
//! formatting shifts never invalidate frozen stems.

use alloc::{string::String, vec::Vec};

use crate::{
    ast::{
        FollowTarget, LiveBlock, MacroDef, SongAutomationValue, SongClipContent, SongClipProp,
        SongDuration, SongRow, SongTimeOffset, SongTimePos,
    },
    types::{Expression, FxStep, MacroBody, PipeHop, PresetBody, Statement, UseItem},
};

/// Canonical location-independent structural byte writer for AST nodes.
#[derive(Default)]
pub(super) struct AstDigestWriter {
    pub(super) buf: Vec<u8>,
}

impl AstDigestWriter {
    pub(super) fn tag(&mut self, tag: u8) {
        self.buf.push(tag);
    }

    pub(super) fn bool(&mut self, v: bool) {
        self.buf.push(u8::from(v));
    }

    pub(super) fn u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub(super) fn f64(&mut self, v: f64) {
        let canonical = if v == 0.0 { 0.0_f64 } else { v };
        self.buf
            .extend_from_slice(&canonical.to_bits().to_le_bytes());
    }

    pub(super) fn str(&mut self, s: &str) {
        self.u64(s.len() as u64);
        self.buf.extend_from_slice(s.as_bytes());
    }

    pub(super) fn opt_str(&mut self, s: Option<&str>) {
        match s {
            Some(v) => {
                self.tag(1);
                self.str(v);
            }
            None => self.tag(0),
        }
    }

    pub(super) fn sorted_expr_map(&mut self, map: &hashbrown::HashMap<String, Expression>) {
        let mut entries: Vec<(&String, &Expression)> = map.iter().collect();
        entries.sort_unstable_by_key(|(a, _)| *a);
        self.u64(entries.len() as u64);
        for (k, v) in entries {
            self.str(k);
            self.expr(v);
        }
    }

    pub(super) fn expr(&mut self, expr: &Expression) {
        match expr {
            Expression::NumberLiteral { value, unit, .. } => {
                self.tag(1);
                self.f64(*value);
                self.opt_str(unit.as_deref());
            }
            Expression::StringLiteral { value, .. } => {
                self.tag(2);
                self.str(value);
            }
            Expression::NoteLiteral {
                note, midi, freq, ..
            } => {
                self.tag(3);
                self.str(note);
                self.f64(*midi);
                self.f64(*freq);
            }
            Expression::RomanNumeral {
                numeral,
                degree,
                quality,
                ..
            } => {
                self.tag(4);
                self.str(numeral);
                self.u64(*degree as u64);
                self.str(quality);
            }
            Expression::SymbolTag { tag, .. } => {
                self.tag(5);
                self.str(tag);
            }
            Expression::Identifier { name, .. } => {
                self.tag(6);
                self.str(name);
            }
            Expression::MemberAccess {
                object, property, ..
            } => {
                self.tag(7);
                self.expr(object);
                self.str(property);
            }
            Expression::ArrayLiteral { elements, .. } => {
                self.tag(8);
                self.u64(elements.len() as u64);
                for el in elements {
                    self.expr(el);
                }
            }
            Expression::ObjectLiteral { properties, .. } => {
                self.tag(9);
                self.sorted_expr_map(properties);
            }
            Expression::BinaryExpression {
                operator,
                left,
                right,
                ..
            } => {
                self.tag(10);
                self.str(operator);
                self.expr(left);
                self.expr(right);
            }
            Expression::UnaryExpression {
                operator, argument, ..
            } => {
                self.tag(11);
                self.str(operator);
                self.expr(argument);
            }
            Expression::FunctionCall {
                callee,
                args,
                named_args,
                ..
            } => {
                self.tag(12);
                self.str(callee);
                self.u64(args.len() as u64);
                for a in args {
                    self.expr(a);
                }
                match named_args {
                    Some(m) => {
                        self.tag(1);
                        self.sorted_expr_map(m);
                    }
                    None => self.tag(0),
                }
            }
            Expression::MethodCall {
                object,
                method,
                args,
                named_args,
                ..
            } => {
                self.tag(13);
                self.expr(object);
                self.str(method);
                self.u64(args.len() as u64);
                for a in args {
                    self.expr(a);
                }
                match named_args {
                    Some(m) => {
                        self.tag(1);
                        self.sorted_expr_map(m);
                    }
                    None => self.tag(0),
                }
            }
            Expression::Block { statements, .. } => {
                self.tag(14);
                self.u64(statements.len() as u64);
                for s in statements {
                    self.stmt(s);
                }
            }
            Expression::Lambda { params, body, .. } => {
                self.tag(15);
                self.u64(params.len() as u64);
                for p in params {
                    self.str(p);
                }
                self.expr(body);
            }
            Expression::Choose {
                choices, weights, ..
            } => {
                self.tag(16);
                self.u64(choices.len() as u64);
                for c in choices {
                    self.expr(c);
                }
                match weights {
                    Some(ws) => {
                        self.tag(1);
                        self.u64(ws.len() as u64);
                        for w in ws {
                            self.expr(w);
                        }
                    }
                    None => self.tag(0),
                }
            }
            Expression::Rand { min, max, .. } => {
                self.tag(17);
                self.expr(min);
                self.expr(max);
            }
            Expression::Probabilistic {
                expr: inner,
                probability,
                ..
            } => {
                self.tag(18);
                self.expr(inner);
                self.f64(*probability);
            }
            Expression::ParamLock { target, params, .. } => {
                self.tag(19);
                self.expr(target);
                self.sorted_expr_map(params);
            }
            Expression::SliceTransform {
                index,
                pitch_shift,
                reverse,
                duration,
                velocity,
                ..
            } => {
                self.tag(20);
                self.u64(*index as u64);
                self.f64(pitch_shift.unwrap_or(f64::NAN));
                self.bool(*reverse);
                self.f64(duration.unwrap_or(f64::NAN));
                self.f64(velocity.unwrap_or(f64::NAN));
            }
            Expression::Sweep {
                from,
                to,
                dur,
                curve,
                ..
            } => {
                self.tag(21);
                self.expr(from);
                self.expr(to);
                match dur {
                    Some(d) => {
                        self.tag(1);
                        self.expr(d);
                    }
                    None => self.tag(0),
                }
                match curve {
                    Some(c) => {
                        self.tag(1);
                        self.expr(c);
                    }
                    None => self.tag(0),
                }
            }
        }
    }

    fn fx_step(&mut self, step: &FxStep) {
        self.str(&step.method);
        self.u64(step.args.len() as u64);
        for a in &step.args {
            self.expr(a);
        }
        self.sorted_expr_map(&step.named_args);
    }

    fn pipe_hop(&mut self, hop: &PipeHop) {
        self.expr(&hop.source);
        self.str(&hop.operator);
        self.expr(&hop.destination);
    }

    fn use_item(&mut self, item: &UseItem) {
        self.str(&item.name);
        self.opt_str(item.alias.as_deref());
    }

    fn song_dur(&mut self, dur: &SongDuration) {
        self.f64(dur.value);
        self.str(&dur.unit);
    }

    fn song_offset(&mut self, off: &SongTimeOffset) {
        self.f64(off.value);
        self.str(&off.unit);
    }

    fn song_pos(&mut self, pos: &SongTimePos) {
        self.u64(u64::from(pos.bar));
        match pos.beat {
            Some(b) => {
                self.tag(1);
                self.u64(u64::from(b));
            }
            None => self.tag(0),
        }
        match &pos.offset {
            Some(off) => {
                self.tag(1);
                self.song_offset(off);
            }
            None => self.tag(0),
        }
    }

    fn song_clip_prop(&mut self, prop: &SongClipProp) {
        match prop {
            SongClipProp::Dur(d) => {
                self.tag(1);
                self.song_dur(d);
            }
            SongClipProp::From(d) => {
                self.tag(2);
                self.song_dur(d);
            }
            SongClipProp::Loop(d) => {
                self.tag(3);
                self.song_dur(d);
            }
            SongClipProp::GainDb(g) => {
                self.tag(4);
                self.f64(*g);
            }
            SongClipProp::FadeIn { dur, curve } => {
                self.tag(5);
                self.song_dur(dur);
                self.opt_str(curve.as_deref());
            }
            SongClipProp::FadeOut { dur, curve } => {
                self.tag(6);
                self.song_dur(dur);
                self.opt_str(curve.as_deref());
            }
            SongClipProp::Mute => self.tag(7),
            SongClipProp::Name(n) => {
                self.tag(8);
                self.str(n);
            }
            SongClipProp::Color(c) => {
                self.tag(9);
                self.str(c);
            }
            SongClipProp::Warp(w) => {
                self.tag(10);
                self.str(w);
            }
            SongClipProp::Bpm(b) => {
                self.tag(11);
                self.f64(*b);
            }
            SongClipProp::Pitch(p) => {
                self.tag(12);
                self.str(p);
            }
            SongClipProp::Reverse => self.tag(13),
            SongClipProp::Morph(d) => {
                self.tag(14);
                self.song_dur(d);
            }
            SongClipProp::Custom { key, val } => {
                self.tag(15);
                self.str(key);
                self.str(val);
            }
        }
    }

    fn song_automation_value(&mut self, val: &SongAutomationValue) {
        self.str(&val.raw);
        match val.num {
            Some(n) => {
                self.tag(1);
                self.f64(n);
            }
            None => self.tag(0),
        }
        self.opt_str(val.unit.as_deref());
        match val.fraction {
            Some((a, b)) => {
                self.tag(1);
                self.u64(u64::from(a));
                self.u64(u64::from(b));
            }
            None => self.tag(0),
        }
    }

    pub(super) fn song_row(&mut self, row: &SongRow) {
        match row {
            SongRow::Section(s) => {
                self.tag(1);
                match &s.pos {
                    Some(p) => {
                        self.tag(1);
                        self.song_pos(p);
                    }
                    None => self.tag(0),
                }
                self.str(&s.section_name);
                self.u64(u64::from(s.repeats));
                match &s.dur {
                    Some(d) => {
                        self.tag(1);
                        self.song_dur(d);
                    }
                    None => self.tag(0),
                }
                match &s.morph {
                    Some(m) => {
                        self.tag(1);
                        self.song_dur(m);
                    }
                    None => self.tag(0),
                }
                self.u64(s.props.len() as u64);
                for entry in &s.props {
                    self.song_clip_prop(&entry.prop);
                }
            }
            SongRow::Track(t) => {
                self.tag(2);
                self.str(&t.track);
                self.song_pos(&t.pos);
                match &t.content {
                    SongClipContent::AudioFile(p) => {
                        self.tag(1);
                        self.str(p);
                    }
                    SongClipContent::PatternOrFn(p) => {
                        self.tag(2);
                        self.str(p);
                    }
                    SongClipContent::SectionRef(sec) => {
                        self.tag(3);
                        self.str(sec);
                    }
                    SongClipContent::SceneTag(tag) => {
                        self.tag(4);
                        self.str(tag);
                    }
                    SongClipContent::Rest => self.tag(5),
                }
                self.u64(t.props.len() as u64);
                for entry in &t.props {
                    self.song_clip_prop(&entry.prop);
                }
            }
            SongRow::Rest(r) => {
                self.tag(3);
                self.str(&r.track);
                self.song_pos(&r.pos);
                match &r.dur {
                    Some(d) => {
                        self.tag(1);
                        self.song_dur(d);
                    }
                    None => self.tag(0),
                }
            }
            SongRow::Marker(m) => {
                self.tag(4);
                self.song_pos(&m.pos);
                self.str(&m.label);
            }
            SongRow::Loop(l) => {
                self.tag(5);
                self.song_pos(&l.start);
                self.song_pos(&l.end);
                self.bool(l.enabled);
            }
            SongRow::Automation(a) => {
                self.tag(6);
                self.str(&a.target);
                self.u64(a.points.len() as u64);
                for pt in &a.points {
                    self.song_pos(&pt.pos);
                    self.song_automation_value(&pt.value);
                    self.opt_str(pt.curve.as_deref());
                }
            }
        }
    }

    fn live_block(&mut self, live: &LiveBlock) {
        match &live.launch_quantization {
            Some(q) => {
                self.tag(1);
                self.song_dur(q);
            }
            None => self.tag(0),
        }
        self.u64(live.rows.len() as u64);
        for row in &live.rows {
            self.str(&row.section);
            self.u64(u64::from(row.repeats));
            match &row.then {
                FollowTarget::Next => self.tag(1),
                FollowTarget::Stop => self.tag(2),
                FollowTarget::Back => self.tag(3),
                FollowTarget::Section(s) => {
                    self.tag(4);
                    self.str(s);
                }
            }
        }
    }

    fn macro_def(&mut self, m: &MacroDef) {
        self.str(&m.name);
        self.expr(&m.initial_value);
        self.u64(m.targets.len() as u64);
        for t in &m.targets {
            self.str(&t.path);
            self.expr(&t.min);
            self.expr(&t.max);
        }
    }

    pub(super) fn stmt(&mut self, stmt: &Statement) {
        match stmt {
            Statement::GlobalSetting { setting, value, .. } => {
                self.tag(1);
                self.str(setting);
                self.expr(value);
            }
            Statement::Declaration {
                kind,
                name,
                module_type,
                init,
                config,
                ..
            } => {
                self.tag(2);
                self.str(kind);
                self.str(name);
                self.opt_str(module_type.as_deref());
                match init {
                    Some(e) => {
                        self.tag(1);
                        self.expr(e);
                    }
                    None => self.tag(0),
                }
                match config {
                    Some(c) => {
                        self.tag(1);
                        self.sorted_expr_map(c);
                    }
                    None => self.tag(0),
                }
            }
            Statement::FunctionDef {
                name, params, body, ..
            } => {
                self.tag(3);
                self.str(name);
                self.u64(params.len() as u64);
                for p in params {
                    self.str(p);
                }
                self.u64(body.len() as u64);
                for s in body {
                    self.stmt(s);
                }
            }
            Statement::Assignment { target, value, .. } => {
                self.tag(4);
                self.expr(target);
                self.expr(value);
            }
            Statement::PipeStatement {
                source,
                operator,
                destination,
                chain,
                ..
            } => {
                self.tag(5);
                self.expr(source);
                self.str(operator);
                self.expr(destination);
                self.u64(chain.len() as u64);
                for hop in chain {
                    self.pipe_hop(hop);
                }
            }
            Statement::LoopStatement { duration, body, .. } => {
                self.tag(6);
                self.expr(duration);
                self.u64(body.len() as u64);
                for s in body {
                    self.stmt(s);
                }
            }
            Statement::SynthDef {
                name, params, body, ..
            } => {
                self.tag(7);
                self.str(name);
                self.u64(params.len() as u64);
                for (p, def) in params {
                    self.str(p);
                    match def {
                        Some(d) => {
                            self.tag(1);
                            self.expr(d);
                        }
                        None => self.tag(0),
                    }
                }
                self.u64(body.len() as u64);
                for s in body {
                    self.stmt(s);
                }
            }
            Statement::PresetDef {
                name, params, body, ..
            } => {
                self.tag(8);
                self.str(name);
                self.u64(params.len() as u64);
                for (p, def) in params {
                    self.str(p);
                    match def {
                        Some(d) => {
                            self.tag(1);
                            self.expr(d);
                        }
                        None => self.tag(0),
                    }
                }
                match body {
                    PresetBody::Instrument(e) => {
                        self.tag(1);
                        self.expr(e);
                    }
                    PresetBody::Fragment(steps) => {
                        self.tag(2);
                        self.u64(steps.len() as u64);
                        for st in steps {
                            self.fx_step(st);
                        }
                    }
                }
            }
            Statement::LegacyMacroDef { name, body, .. } => {
                self.tag(9);
                self.str(name);
                match body {
                    MacroBody::Transform(e) => {
                        self.tag(1);
                        self.expr(e);
                    }
                    MacroBody::Block(stmts) => {
                        self.tag(2);
                        self.u64(stmts.len() as u64);
                        for s in stmts {
                            self.stmt(s);
                        }
                    }
                }
            }
            Statement::MacroDef(m) => {
                self.tag(10);
                self.macro_def(m);
            }
            Statement::ExpressionStatement { expression, .. } => {
                self.tag(11);
                self.expr(expression);
            }
            Statement::Return { value, .. } => {
                self.tag(12);
                match value {
                    Some(v) => {
                        self.tag(1);
                        self.expr(v);
                    }
                    None => self.tag(0),
                }
            }
            Statement::ModuleDef { name, body, .. } => {
                self.tag(13);
                self.str(name);
                self.u64(body.len() as u64);
                for s in body {
                    self.stmt(s);
                }
            }
            Statement::Use {
                source,
                items,
                alias,
                ..
            } => {
                self.tag(14);
                self.expr(source);
                match items {
                    Some(list) => {
                        self.tag(1);
                        self.u64(list.len() as u64);
                        for it in list {
                            self.use_item(it);
                        }
                    }
                    None => self.tag(0),
                }
                self.opt_str(alias.as_deref());
            }
            Statement::UseSamplePack { name, source, .. } => {
                self.tag(15);
                self.str(name);
                self.str(source);
            }
            Statement::AliasDirective {
                canonical, aliases, ..
            } => {
                self.tag(16);
                self.str(canonical);
                self.u64(aliases.len() as u64);
                for a in aliases {
                    self.str(a);
                }
            }
            Statement::TestBlock { name, body, .. } => {
                self.tag(17);
                self.str(name);
                self.u64(body.len() as u64);
                for s in body {
                    self.stmt(s);
                }
            }
            Statement::Song(s) => {
                self.tag(18);
                self.u64(s.rows.len() as u64);
                for r in &s.rows {
                    self.song_row(r);
                }
            }
            Statement::Mix(_) => {
                self.tag(19);
            }
            Statement::Live(l) => {
                self.tag(20);
                self.live_block(l);
            }
            Statement::Harmony { pattern, .. } => {
                self.tag(21);
                self.expr(pattern);
            }
        }
    }
}
