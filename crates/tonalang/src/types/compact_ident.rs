//! Zero-allocation inline compact identifiers (`<= 24` bytes on stack) and symbol interning (`Track O.1`).

use alloc::{boxed::Box, string::String, vec::Vec};
use core::{
    borrow::Borrow,
    fmt,
    hash::{Hash, Hasher},
    ops::Deref,
};

use hashbrown::HashMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Maximum UTF-8 byte length stored inline on the stack inside [`CompactIdent`] without heap allocation.
/// With 22 bytes inline buffer + 1 byte length + 1 byte enum discriminant = exact 24 bytes (3 words).
pub const MAX_INLINE_IDENT_BYTES: usize = 22;

/// Compact inline identifier storing strings up to [`MAX_INLINE_IDENT_BYTES`] (`22` bytes).
///
/// Stores short strings inline on the stack with zero heap allocations, falling back to a
/// boxed slice only for longer identifiers. Exact 24-byte footprint identical to `String`.
#[derive(Clone)]
pub enum CompactIdent {
    /// Stack-allocated UTF-8 identifier (`<= 22` bytes).
    Inline {
        len: u8,
        buf: [u8; MAX_INLINE_IDENT_BYTES],
    },
    /// Heap-allocated UTF-8 identifier (`> 22` bytes).
    Heap(Box<str>),
}

impl CompactIdent {
    /// Creates an empty [`CompactIdent`] inline on the stack.
    #[inline]
    #[must_use]
    pub const fn empty() -> Self {
        Self::Inline {
            len: 0,
            buf: [0u8; MAX_INLINE_IDENT_BYTES],
        }
    }

    /// Creates a [`CompactIdent`] from a string slice, storing it inline when `s.len() <= MAX_INLINE_IDENT_BYTES`.
    #[must_use]
    pub fn new(s: &str) -> Self {
        let bytes = s.as_bytes();
        if bytes.len() <= MAX_INLINE_IDENT_BYTES {
            let mut buf = [0u8; MAX_INLINE_IDENT_BYTES];
            buf[..bytes.len()].copy_from_slice(bytes);
            Self::Inline {
                len: bytes.len() as u8,
                buf,
            }
        } else {
            Self::Heap(String::from(s).into_boxed_str())
        }
    }

    /// Appends a character to this identifier, growing into a heap allocation if length exceeds 22 bytes.
    pub fn push(&mut self, c: char) {
        let mut buf = [0u8; 4];
        let s = c.encode_utf8(&mut buf);
        self.push_str(s);
    }

    /// Appends a string slice to this identifier, growing into a heap allocation if length exceeds 22 bytes.
    pub fn push_str(&mut self, s: &str) {
        match self {
            Self::Inline { len, buf } => {
                let add_bytes = s.as_bytes();
                let new_len = (*len as usize) + add_bytes.len();
                if new_len <= MAX_INLINE_IDENT_BYTES {
                    buf[(*len as usize)..new_len].copy_from_slice(add_bytes);
                    *len = new_len as u8;
                } else {
                    let mut owned = String::with_capacity(new_len);
                    match core::str::from_utf8(&buf[..(*len as usize)]) {
                        Ok(cur_str) => owned.push_str(cur_str),
                        Err(err) => {
                            tracing::warn!(error = %err, "Corrupt inline CompactIdent UTF-8 bytes");
                        }
                    }
                    owned.push_str(s);
                    *self = Self::Heap(owned.into_boxed_str());
                }
            }
            Self::Heap(current) => {
                let mut owned = String::with_capacity(current.len() + s.len());
                owned.push_str(current.as_ref());
                owned.push_str(s);
                *self = Self::Heap(owned.into_boxed_str());
            }
        }
    }

    /// Returns `true` if this identifier is stored inline on the stack with zero heap allocation.
    #[inline]
    #[must_use]
    pub const fn is_inline(&self) -> bool {
        matches!(self, Self::Inline { .. })
    }

    /// Borrows the underlying UTF-8 string slice.
    #[inline]
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Inline { len, buf } => {
                core::str::from_utf8(&buf[..(*len as usize)]).unwrap_or("")
            }
            Self::Heap(s) => s.as_ref(),
        }
    }
}

impl Default for CompactIdent {
    fn default() -> Self {
        Self::new("")
    }
}

impl Deref for CompactIdent {
    type Target = str;

    #[inline]
    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl AsRef<str> for CompactIdent {
    #[inline]
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl Borrow<str> for CompactIdent {
    #[inline]
    fn borrow(&self) -> &str {
        self.as_str()
    }
}

impl PartialEq for CompactIdent {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
    }
}

impl PartialEq<str> for CompactIdent {
    #[inline]
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for CompactIdent {
    #[inline]
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl PartialEq<CompactIdent> for &str {
    #[inline]
    fn eq(&self, other: &CompactIdent) -> bool {
        *self == other.as_str()
    }
}

impl PartialEq<CompactIdent> for str {
    #[inline]
    fn eq(&self, other: &CompactIdent) -> bool {
        self == other.as_str()
    }
}

impl PartialEq<String> for CompactIdent {
    #[inline]
    fn eq(&self, other: &String) -> bool {
        self.as_str() == other.as_str()
    }
}

impl PartialEq<CompactIdent> for String {
    #[inline]
    fn eq(&self, other: &CompactIdent) -> bool {
        self.as_str() == other.as_str()
    }
}

impl Eq for CompactIdent {}

impl PartialOrd for CompactIdent {
    #[inline]
    fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for CompactIdent {
    #[inline]
    fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        self.as_str().cmp(other.as_str())
    }
}

impl Hash for CompactIdent {
    #[inline]
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_str().hash(state);
    }
}

impl fmt::Debug for CompactIdent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

impl fmt::Display for CompactIdent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self.as_str(), f)
    }
}

impl From<&str> for CompactIdent {
    #[inline]
    fn from(s: &str) -> Self {
        Self::new(s)
    }
}

impl From<&String> for CompactIdent {
    #[inline]
    fn from(s: &String) -> Self {
        Self::new(s.as_str())
    }
}

impl From<String> for CompactIdent {
    #[inline]
    fn from(s: String) -> Self {
        if s.len() <= MAX_INLINE_IDENT_BYTES {
            Self::new(&s)
        } else {
            Self::Heap(s.into_boxed_str())
        }
    }
}

impl From<CompactIdent> for String {
    #[inline]
    fn from(ident: CompactIdent) -> Self {
        ident.to_string()
    }
}

impl From<&CompactIdent> for String {
    #[inline]
    fn from(ident: &CompactIdent) -> Self {
        ident.to_string()
    }
}

impl Serialize for CompactIdent {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for CompactIdent {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Ok(Self::from(s))
    }
}

/// Compact 32-bit handle for an interned [`CompactIdent`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SymbolId(pub u32);

/// Arena-style symbol interner backed by [`CompactIdent`] entries.
#[derive(Debug, Default, Clone)]
pub struct SymbolInterner {
    map: HashMap<CompactIdent, SymbolId>,
    symbols: Vec<CompactIdent>,
}

impl SymbolInterner {
    /// Creates an empty [`SymbolInterner`] with pre-allocated capacity.
    #[must_use]
    pub fn with_capacity(cap: usize) -> Self {
        Self {
            map: HashMap::with_capacity(cap),
            symbols: Vec::with_capacity(cap),
        }
    }

    /// Interns `symbol` and returns its deduplicated [`SymbolId`].
    pub fn intern(&mut self, symbol: &str) -> SymbolId {
        let compact = CompactIdent::new(symbol);
        self.intern_ident(&compact)
    }

    /// Interns a [`CompactIdent`] and returns its deduplicated [`SymbolId`].
    pub fn intern_ident(&mut self, ident: &CompactIdent) -> SymbolId {
        if let Some(&id) = self.map.get(ident) {
            return id;
        }
        let id = SymbolId(self.symbols.len() as u32);
        self.symbols.push(ident.clone());
        self.map.insert(ident.clone(), id);
        id
    }

    /// Resolves a [`SymbolId`] back to its [`CompactIdent`].
    #[must_use]
    pub fn resolve(&self, id: SymbolId) -> Option<&CompactIdent> {
        self.symbols.get(id.0 as usize)
    }

    /// Returns the number of unique interned symbols.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.symbols.len()
    }

    /// Returns `true` if no symbols have been interned.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.symbols.is_empty()
    }

    /// Clears all interned symbols while retaining allocated capacity.
    pub fn clear(&mut self) {
        self.map.clear();
        self.symbols.clear();
    }

    /// Pre-interns `symbol` into the table when the caller does not need the returned [`SymbolId`].
    pub fn record(&mut self, symbol: &str) {
        let _id = self.intern(symbol);
    }

    /// Interns all identifiers, declarations, and property names across a parsed [`crate::types::Program`].
    pub fn intern_program(&mut self, program: &crate::types::Program) {
        for stmt in &program.body {
            self.intern_statement(stmt);
        }
    }

    fn intern_statement(&mut self, stmt: &crate::types::Statement) {
        use crate::types::{MacroBody, PresetBody, Statement};
        match stmt {
            Statement::GlobalSetting { setting, value, .. } => {
                self.record(setting);
                self.intern_expression(value);
            }
            Statement::Declaration {
                name,
                module_type,
                init,
                config,
                ..
            } => {
                self.record(name);
                if let Some(mt) = module_type {
                    self.record(mt);
                }
                if let Some(e) = init {
                    self.intern_expression(e);
                }
                if let Some(cfg) = config {
                    for (k, v) in cfg {
                        self.record(k);
                        self.intern_expression(v);
                    }
                }
            }
            Statement::Assignment { target, value, .. } => {
                self.intern_expression(target);
                self.intern_expression(value);
            }
            Statement::PipeStatement {
                source,
                destination,
                chain,
                ..
            } => {
                self.intern_expression(source);
                self.intern_expression(destination);
                for hop in chain {
                    self.intern_expression(&hop.source);
                    self.intern_expression(&hop.destination);
                }
            }
            Statement::LoopStatement { duration, body, .. } => {
                self.intern_expression(duration);
                for s in body {
                    self.intern_statement(s);
                }
            }
            Statement::FunctionDef {
                name, params, body, ..
            } => {
                self.record(name);
                for p in params {
                    self.record(p);
                }
                for s in body {
                    self.intern_statement(s);
                }
            }
            Statement::SynthDef {
                name, params, body, ..
            } => {
                self.record(name);
                for (p, def) in params {
                    self.record(p);
                    if let Some(e) = def {
                        self.intern_expression(e);
                    }
                }
                for s in body {
                    self.intern_statement(s);
                }
            }
            Statement::PresetDef {
                name, params, body, ..
            } => {
                self.record(name);
                for (p, def) in params {
                    self.record(p);
                    if let Some(e) = def {
                        self.intern_expression(e);
                    }
                }
                match body {
                    PresetBody::Instrument(e) => self.intern_expression(e),
                    PresetBody::Fragment(steps) => {
                        for step in steps {
                            self.record(&step.method);
                            for a in &step.args {
                                self.intern_expression(a);
                            }
                            for (k, v) in &step.named_args {
                                self.record(k);
                                self.intern_expression(v);
                            }
                        }
                    }
                }
            }
            Statement::LegacyMacroDef { name, body, .. } => {
                self.record(name);
                match body {
                    MacroBody::Transform(e) => self.intern_expression(e),
                    MacroBody::Block(stmts) => {
                        for s in stmts {
                            self.intern_statement(s);
                        }
                    }
                }
            }
            Statement::MacroDef(macro_def) => {
                self.record(&macro_def.name);
                self.intern_expression(&macro_def.initial_value);
                for target in &macro_def.targets {
                    self.record(&target.path);
                    self.intern_expression(&target.min);
                    self.intern_expression(&target.max);
                }
            }
            Statement::ModuleDef { name, body, .. } | Statement::TestBlock { name, body, .. } => {
                self.record(name);
                for s in body {
                    self.intern_statement(s);
                }
            }
            Statement::ExpressionStatement { expression, .. }
            | Statement::Return {
                value: Some(expression),
                ..
            } => self.intern_expression(expression),
            Statement::Return { value: None, .. }
            | Statement::Use { .. }
            | Statement::UseSamplePack { .. }
            | Statement::AliasDirective { .. }
            | Statement::Song(_)
            | Statement::Mix(_)
            | Statement::Live(_)
            | Statement::Harmony { .. } => {}
        }
    }

    fn intern_expression(&mut self, expr: &crate::types::Expression) {
        use crate::types::Expression;
        match expr {
            Expression::Identifier { name, .. } => {
                self.record(name);
            }
            Expression::SymbolTag { tag, .. } => {
                self.record(tag);
            }
            Expression::MemberAccess {
                object, property, ..
            } => {
                self.intern_expression(object);
                self.record(property);
            }
            Expression::FunctionCall {
                callee,
                args,
                named_args,
                ..
            } => {
                self.record(callee);
                for a in args {
                    self.intern_expression(a);
                }
                if let Some(named) = named_args {
                    for (k, v) in named {
                        self.record(k);
                        self.intern_expression(v);
                    }
                }
            }
            Expression::MethodCall {
                object,
                method,
                args,
                named_args,
                ..
            } => {
                self.intern_expression(object);
                self.record(method);
                for a in args {
                    self.intern_expression(a);
                }
                if let Some(named) = named_args {
                    for (k, v) in named {
                        self.record(k);
                        self.intern_expression(v);
                    }
                }
            }
            Expression::ArrayLiteral { elements, .. } => {
                for el in elements {
                    self.intern_expression(el);
                }
            }
            Expression::ObjectLiteral { properties, .. } => {
                for (k, v) in properties {
                    self.record(k);
                    self.intern_expression(v);
                }
            }
            Expression::BinaryExpression { left, right, .. } => {
                self.intern_expression(left);
                self.intern_expression(right);
            }
            Expression::UnaryExpression { argument, .. }
            | Expression::Probabilistic { expr: argument, .. } => {
                self.intern_expression(argument);
            }
            Expression::Block { statements, .. } => {
                for s in statements {
                    self.intern_statement(s);
                }
            }
            Expression::Sweep {
                from,
                to,
                dur,
                curve,
                ..
            } => {
                self.intern_expression(from);
                self.intern_expression(to);
                if let Some(d) = dur {
                    self.intern_expression(d);
                }
                if let Some(c) = curve {
                    self.intern_expression(c);
                }
            }
            Expression::ParamLock { target, params, .. } => {
                self.intern_expression(target);
                for (k, v) in params {
                    self.record(k);
                    self.intern_expression(v);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::Lexer;

    #[test]
    fn test_compact_identifier_zero_alloc() {
        let script_50_lines = r"
bpm: 128
root: C3
scale: #minor
swing: 0.58

kick  = Drum(#kick, pitch: 52hz, decay: 260ms).tape(0.28)
snare = Drum(#snare, snappy: 0.75)
hats  = Drum(#hat_closed, decay: 55ms)
drums = Bus(kick, snare, hats).compress(-16db, ratio: 4.0).tape(0.22)

sub   = Sine(attack: 5ms, decay: 220ms).mono_maker(110hz)
acid  = Saw(cutoff: 620hz, res: 0.78, env_mod: 0.65)
bass  = Bus(sub, acid).compress(-14db, ratio: 4.0)

keys  = Saw(voices: 6, detune: 14cents)
    .lpf(1.4khz, res: 0.3, type: #ladder)
    .chorus(rate: 0.4hz, depth: 0.25)
    .reverb(mix: 0.28, size: 0.78)

lead  = Layer(
    Saw(detune: -12cents),
    Saw(detune: +12cents),
    Pulse(octave: -1, timbre: 0.35),
).lpf(2.2khz, res: 0.35, type: #ladder).delay(time: 3/16, feedback: 0.38, mix: 0.24)

space = Bus().reverb(decay: 3.2s, size: 0.88)
mix {
    drums space: -12db
    keys  space: -8db
}

kick.duck(bass, keys, amount: 0.85, release: 90ms)

#intro 8bars {
    hats  [x(5, 8)]
    keys  [Cm9:2bars Fm9:2bars Abmaj7:2bars G7:2bars].voice_lead()
}

#drop 16bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ x _]
    snare [_ _ _ _  X _ _ o  _ _ _ _  X _ _ _]
    hats  [_ x _ x  _ x _ x  _ x _ x  _ x [x x] x]
    bass  [C2 _ C2 Eb2  F2 _ Ab1 Bb1]
    keys  ([Cm9:1bar Fm9:1bar Abmaj7:1bar G7:1bar] * 4).voice_lead()
    lead  [1 _ 3 5  4 _ 2 1]
    last(1bar) {
        snare.roll(16).vel(0.3 -> 1.0)
    }
}

song {
    #intro
    #drop
}
";
        let tokens = Lexer::new(script_50_lines)
            .tokenize()
            .expect("tokenize 50-line script");
        assert!(tokens.len() > 100);

        let mut interner = SymbolInterner::with_capacity(128);
        for tok in &tokens {
            if !tok.value.is_empty() && tok.value.len() <= MAX_INLINE_IDENT_BYTES {
                interner.record(&tok.value);
            }
        }

        // Run 1,000 cycles of CompactIdent creation & lookup across all identifier tokens <= 23 bytes
        let mut inline_count = 0usize;
        for _ in 0..1_000 {
            for tok in &tokens {
                if !tok.value.is_empty() && tok.value.len() <= MAX_INLINE_IDENT_BYTES {
                    let ident = CompactIdent::new(&tok.value);
                    assert!(
                        ident.is_inline(),
                        "Identifier '{}' (len={}) must be stored inline without heap allocation",
                        tok.value,
                        tok.value.len()
                    );
                    assert_eq!(ident.as_str(), tok.value.as_str());
                    let sym_id = interner.intern(&tok.value);
                    assert_eq!(
                        interner.resolve(sym_id).map(CompactIdent::as_str),
                        Some(tok.value.as_str())
                    );
                    inline_count += 1;
                }
            }
        }
        assert!(inline_count >= 100_000);

        // Verify exact 24-byte struct size (3 words on 64-bit systems)
        assert_eq!(core::mem::size_of::<CompactIdent>(), 24);
        assert_eq!(core::mem::size_of::<SymbolId>(), 4);

        // Verify exact 22-byte boundary is stored inline on stack
        let ident_22 = CompactIdent::new("twenty_two_byte_iden22");
        assert_eq!(ident_22.len(), 22);
        assert!(ident_22.is_inline());

        // Verify > 22 bytes falls back to heap
        let ident_23 = CompactIdent::new("twenty_three_byte_ident");
        assert_eq!(ident_23.len(), 23);
        assert!(!ident_23.is_inline());

        // Verify Evaluator::compile populates its SymbolInterner with all AST symbols
        let parsed = crate::parser::parse_script(script_50_lines).expect("parse 50-line script");
        let mut evaluator = crate::evaluator::Evaluator::new();
        let _graph = evaluator.compile(&parsed);
        assert!(
            evaluator.symbols.len() >= 25,
            "Expected Evaluator::compile to intern AST identifiers, got {}",
            evaluator.symbols.len()
        );
    }
}
