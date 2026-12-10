//! Recursive-descent AST Parser for `Tona`.

use alloc::{
    boxed::Box,
    string::{String, ToString},
    vec,
    vec::Vec,
};

use hashbrown::HashMap;

pub(crate) use crate::types::CompactIdent;
use crate::{
    lexer::constants::{
        GLOBAL_SETTING_KEYWORDS, KW_ALIAS, KW_AS, KW_EFFECT, KW_EVERY, KW_EXPORT, KW_FILTER,
        KW_FROM, KW_IMPORT, KW_MACRO, KW_MOD, KW_MODULE, KW_PRESET, KW_PUB, KW_SAMPLE,
        KW_SAMPLE_PACK, KW_SCALE, KW_SECTION, KW_SYNTH, KW_TEST, KW_USE, KW_VOICE,
        SECTION_KEYWORDS, SECTION_NAME_KEYWORDS,
    },
    theory::parse_note,
    types::{
        Diagnostic, Expression, FxStep, MacroBody, PipeHop, PresetBody, Program, SourceLocation,
        Statement, SymbolInterner, Token, TokenType, UseItem,
    },
};

/// Positional and named call arguments produced by [`Parser::parse_call_arguments`].
pub(crate) type CallArguments = (Vec<Expression>, Option<HashMap<String, Expression>>);

/// Optional `over <dur>` duration and `curve: <curve>` expression tail of an arrow-sweep.
pub(crate) type SweepTail = (Option<Box<Expression>>, Option<Box<Expression>>);

/// Unwound chained effect call representation `(method_name, positional_args, named_args, location)`.
pub(crate) type UnwoundFxCall = (
    String,
    Vec<Expression>,
    Option<HashMap<String, Expression>>,
    SourceLocation,
);

/// Maximum nesting depth of expressions (parentheses, calls, arrays) the parser accepts.
/// Deeper input is rejected with a diagnostic instead of recursing further.
pub const MAX_EXPRESSION_NESTING_DEPTH: usize = 32;
/// Diagnostic reported when input nests deeper than [`MAX_EXPRESSION_NESTING_DEPTH`].
pub const NESTING_LIMIT_DIAGNOSTIC: &str = "Maximum expression nesting depth exceeded";
/// Synthetic method name emitted when invoking a callable expression directly (`f(5)(10)` or `((x) => x)(7)`).
pub(crate) const CALL_INVOKE_METHOD: &str = "__call__";
/// Synthetic method name emitted for single-element postfix array indexing (`arr[2]`).
pub(crate) const ARRAY_INDEX_METHOD: &str = "__index__";

/// Canonical rest glyph (SPEC §5.1). `.` compact-grid rests desugar to this.
pub(crate) const REST_GLYPH: &str = "_";
/// Tie / hold-previous glyph (SPEC §5.1).
pub(crate) const TIE_GLYPH: &str = "~";

/// Sentinel EOF token returned when querying an empty or exhausted token stream.
pub(crate) static EOF_TOKEN: Token = Token {
    token_type: TokenType::Eof,
    value: CompactIdent::empty(),
    num_value: None,
    unit: None,
    start: SourceLocation {
        line: 1,
        column: 1,
        offset: 0,
    },
    end: SourceLocation {
        line: 1,
        column: 1,
        offset: 0,
    },
};

/// Returns true for the drum "hit" glyphs (`X` accent, `x` hit, `o` ghost) used in glyph runs.
pub(crate) const fn is_hit_glyph(c: char) -> bool {
    matches!(c, 'x' | 'X' | 'o')
}

/// Returns true for characters the lexer folds into one identifier inside a compact glyph run:
/// the hit glyphs plus the canonical `_` rest (SPEC §0.2: `[____x___]` ≡ `[_ _ _ _ x _ _ _]`).
/// `.` and `-` are separate tokens and are expanded by the pattern-step parser directly.
pub(crate) const fn is_glyph_run_char(c: char) -> bool {
    is_hit_glyph(c) || c == '_'
}

/// Builds a pattern-step glyph as an [`Expression::Identifier`]; the evaluator interprets the
/// single-character glyph (`x`/`X`/`o`/`_`/`-`) with its canonical velocity/rest/tie semantics.
pub(crate) fn pattern_glyph(glyph: &str, loc: SourceLocation) -> Expression {
    Expression::Identifier {
        name: CompactIdent::new(glyph),
        loc,
    }
}

/// Pattern-setter methods (SPEC §0.5/§0.8): the universal setter `.play` and its readability
/// aliases `.notes`/`.melody`/`.chords`/`.degrees`. Used to recognise the space-separated
/// parenthesized-pattern form `lead.notes (riff + 1.octave).reverse()` where trailing transforms
/// must compose on the pattern argument rather than chain onto the receiving node.
pub(crate) const fn is_pattern_setter_method(method: &str) -> bool {
    method.eq_ignore_ascii_case("play")
        || method.eq_ignore_ascii_case("notes")
        || method.eq_ignore_ascii_case("melody")
        || method.eq_ignore_ascii_case("chords")
        || method.eq_ignore_ascii_case("degrees")
        || method.eq_ignore_ascii_case("line")
        || method.eq_ignore_ascii_case("progression")
        || method.eq_ignore_ascii_case("play_chords")
}

/// Recursive-descent parser for the `Tona` music language.
///
/// Transforms a token stream from the lexer into an AST of [`Statement`] and
/// [`Expression`] nodes. Reports syntax errors as [`Diagnostic`] messages
/// rather than panicking, enabling partial parsing for IDE features.
#[derive(Debug)]
pub struct Parser {
    pub(crate) tokens: Vec<Token>,
    pub(crate) current: usize,
    pub diagnostics: Vec<Diagnostic>,
    pub interner: SymbolInterner,
    /// True while parsing the steps of a pattern array (`[...]`). In this context a space-separated
    /// signed number like `+2`/`-1` is a relative-walk step (SPEC §0.6), not binary arithmetic, so
    /// the additive parser must not consume it across a step boundary.
    pub(crate) in_pattern: bool,
    /// Current expression recursion depth, capped to prevent stack overflow on deeply nested inputs.
    pub(crate) recursion_depth: usize,
    /// Current function/method call argument list depth.
    pub(crate) call_depth: usize,
    /// Current config/object literal block depth.
    pub(crate) config_depth: usize,
    /// Current parenthesized grouping depth.
    pub(crate) paren_depth: usize,
    /// Depth inside the RHS of a `track.param = ...` member-access assignment.
    pub(super) assign_member_rhs_depth: usize,
    /// Depth inside `#section` / timing blocks.
    pub(super) section_depth: usize,
    /// Active top-level/block bindings initialized to a decibel expression (`lo_g = -12db`).
    pub(super) db_const_bindings: HashMap<String, f64>,
    /// Active bindings initialized to scalar/quantity expressions (`hi_f = 3.2khz`).
    pub(super) const_value_bindings: hashbrown::HashSet<String>,
    /// Active bindings initialized to non-scalar expressions (`flt = LadderFilter(...)`).
    pub(super) non_scalar_bindings: hashbrown::HashSet<String>,
    /// Identifiers consumed by parser-side decibel sweep constant folding.
    pub(super) rewritten_sweep_idents: hashbrown::HashSet<String>,
    /// Stack of currently active lambda parameter scopes.
    pub(crate) lambda_params: Vec<Vec<String>>,
    /// Set of track names declared as `Voice(...)`.
    pub(crate) voice_tracks: hashbrown::HashSet<String>,
    /// Set of locally declared names known not to be `Voice` tracks.
    pub(crate) known_non_voice_tracks: hashbrown::HashSet<String>,
    /// Scoped multi-kit bindings (`name = kit { ... }`) mapped to their declared voice names.
    pub(super) scoped_kits: scoped_kits::ScopedKitMap,
    /// True once a `use`/`import`/`from` statement has been parsed in the current file.
    pub(crate) has_imports: bool,
    /// Global beats per bar (default 4.0).
    pub(crate) beats_per_bar: f64,
}

impl Parser {
    /// Creates a new parser from a pre-tokenized token stream.
    #[must_use]
    pub fn new(tokens: Vec<Token>) -> Self {
        let cap = (tokens.len() / 2).max(16);
        Self {
            tokens,
            current: 0,
            diagnostics: Vec::new(),
            interner: SymbolInterner::with_capacity(cap),
            in_pattern: false,
            recursion_depth: 0,
            call_depth: 0,
            config_depth: 0,
            paren_depth: 0,
            assign_member_rhs_depth: 0,
            section_depth: 0,
            db_const_bindings: HashMap::new(),
            const_value_bindings: hashbrown::HashSet::new(),
            non_scalar_bindings: hashbrown::HashSet::new(),
            rewritten_sweep_idents: hashbrown::HashSet::new(),
            lambda_params: Vec::new(),
            voice_tracks: hashbrown::HashSet::new(),
            known_non_voice_tracks: hashbrown::HashSet::new(),
            scoped_kits: HashMap::new(),
            has_imports: false,
            beats_per_bar: 4.0,
        }
    }

    /// Returns `true` if `name` matches a parameter in any currently active lambda scope.
    #[inline]
    pub(crate) fn is_lambda_param(&self, name: &str) -> bool {
        self.lambda_params
            .iter()
            .any(|scope| scope.iter().any(|p| p == name))
    }

    /// Returns `true` if the parser is currently inside a function or method call argument list.
    #[inline]
    #[must_use]
    pub const fn in_call_arguments(&self) -> bool {
        self.call_depth > 0
    }

    /// Returns `true` if the parser is currently inside a config block or struct/object literal.
    #[inline]
    #[must_use]
    pub const fn in_config_block(&self) -> bool {
        self.config_depth > 0
    }

    /// Returns `true` if the parser is currently inside parenthesized grouping expressions.
    #[inline]
    #[must_use]
    pub const fn in_parentheses(&self) -> bool {
        self.paren_depth > 0
    }

    /// Returns `true` if the parser is currently within any nested sub-expression context.
    #[inline]
    #[must_use]
    pub const fn in_subexpression(&self) -> bool {
        self.call_depth > 0 || self.config_depth > 0 || self.paren_depth > 0
    }

    /// Parses the full token stream into a [`Program`] AST.
    ///
    /// Consumes all tokens, collecting parse errors into [`Self::diagnostics`]
    /// rather than aborting. Returns a partial AST even when errors occur.
    pub fn parse(&mut self) -> Program {
        self.current = 0;
        self.diagnostics.clear();
        let mut body = Vec::new();

        while !self.is_at_end() {
            match self.parse_statement_group() {
                Ok(stmts) => body.extend(stmts),
                Err(err_msg) => {
                    let peek_tok = self.peek();
                    self.diagnostics.push(Diagnostic::new(
                        err_msg,
                        peek_tok.start.line,
                        peek_tok.start.column,
                        crate::types::constants::SEVERITY_ERROR,
                    ));
                    self.synchronize();
                }
            }
        }

        self.mark_rewritten_sweep_declarations(&mut body);
        self.rewrite_scoped_kit_refs(&mut body);
        Program { body }
    }

    /// Returns true if `token_type` can be treated as an identifier in non-keyword positions.
    #[must_use]
    pub const fn is_identifier_like_token(token_type: &TokenType) -> bool {
        matches!(
            token_type,
            TokenType::Ident
                | TokenType::Mod
                | TokenType::Every
                | TokenType::Loop
                | TokenType::Section
                | TokenType::Let
                | TokenType::Const
                | TokenType::Synth
                | TokenType::Filter
                | TokenType::Effect
                | TokenType::Sample
                | TokenType::Seq
                | TokenType::Fn
                | TokenType::Return
                | TokenType::Bpm
                | TokenType::Root
                | TokenType::Scale
                | TokenType::RomanNum
                | TokenType::Note
                | TokenType::Module
                | TokenType::Use
                | TokenType::Alias
                | TokenType::From
                | TokenType::As
                | TokenType::SamplePack
                | TokenType::Plugin
                | TokenType::Test
                | TokenType::Assert
        )
    }

    /// Returns true if the current token can be treated as an identifier.
    ///
    /// `Tona` keywords are context-sensitive — many keyword tokens (`bpm`,
    /// `root`, `scale`, etc.) can also serve as identifiers in non-keyword positions.
    #[must_use]
    pub fn is_identifier_like(&self) -> bool {
        !self.is_at_end() && Self::is_identifier_like_token(&self.peek().token_type)
    }

    /// Consumes and returns the current token if it is identifier-like, or returns an error.
    ///
    /// Uses [`Self::is_identifier_like`] to determine eligibility, producing a
    /// descriptive error with source location on failure.
    ///
    /// # Errors
    ///
    /// Returns an error message if the current token is not identifier-like.
    pub fn consume_identifier_like(&mut self, err_msg: &str) -> Result<Token, String> {
        if self.is_identifier_like() {
            Ok(self.advance())
        } else {
            let tok = self.peek();
            Err(alloc::format!(
                "{} (got '{}' at line {}, col {})",
                err_msg,
                tok.value,
                tok.start.line,
                tok.start.column
            ))
        }
    }

    /// Rejects a binding **name** token that lexed as a musical
    /// [`TokenType::Note`] pitch or [`TokenType::RomanNum`] chord-degree literal
    /// (FU3).
    pub(crate) fn reject_musical_binding_name(
        name_tok: &Token,
        context: &str,
    ) -> Result<(), String> {
        let literal_kind = match name_tok.token_type {
            TokenType::Note => "musical note-pitch",
            TokenType::RomanNum => "roman-numeral chord degree",
            _ => {
                if name_tok.value.contains('#') || name_tok.value.contains('°') {
                    return Err(alloc::format!(
                        "'{name}' cannot be used as a {context} name because '#' is not a valid \
                         identifier character (at line {line}, col {col}); it belongs only in a \
                         pitch/chord literal (e.g. 'F#2') or a '#symbol' tag. Use a plain \
                         identifier name.",
                        name = name_tok.value,
                        line = name_tok.start.line,
                        col = name_tok.start.column,
                    ));
                }
                if matches!(name_tok.value.chars().next(), Some('A'..='G'))
                    && !name_tok.value.contains('_')
                    && !crate::audio_engine_bridge::is_known_audio_module(&name_tok.value)
                    && crate::theory::is_chord_symbol(&name_tok.value)
                {
                    return Err(alloc::format!(
                        "'{name}' cannot be used as a {context} name because it is spelled like a \
                         chord symbol (at line {line}, col {col}, SPEC.md §3); use a \
                         lower_snake_case name instead.",
                        name = name_tok.value,
                        line = name_tok.start.line,
                        col = name_tok.start.column,
                    ));
                }
                return Ok(());
            }
        };
        Err(alloc::format!(
            "'{name}' cannot be used as a {context} name because it is a reserved \
             {literal_kind} literal (at line {line}, col {col}); any later reference \
             would be parsed as that musical literal instead of this binding, so the \
             node would be orphaned and render silently. Use a non-note, \
             non-roman-numeral name (e.g. '{name}_1' or 'my_{name}').",
            name = name_tok.value,
            line = name_tok.start.line,
            col = name_tok.start.column,
        ))
    }

    /// Rejects a section or arrangement keyword (`drop`, `slow`, `last`, `song`, ...) as the name
    /// of a binding. Every later statement that starts with the name is parsed as the keyword
    /// (`slow * 300hz -> bass.cutoff`, a `drop -3db` mix row), so the binding could never be
    /// used and the resulting errors pointed at unrelated lines.
    fn reject_keyword_binding_name(
        name: &str,
        loc: &crate::types::SourceLocation,
    ) -> Result<(), String> {
        // `scene` stays available: it is the conventional name of the video output track
        // (`scene = VideoOut(...)`, SPEC.md §15), which is never addressed at statement start.
        let is_keyword = crate::lexer::constants::SECTION_KEYWORDS
            .iter()
            .any(|keyword| keyword.eq_ignore_ascii_case(name))
            && !name.eq_ignore_ascii_case(crate::lexer::constants::KW_SCENE);
        if !is_keyword {
            return Ok(());
        }
        Err(alloc::format!(
            "'{name}' cannot be used as a binding name because it is a reserved word \
             (at line {line}, col {col}); a later statement starting with '{name}' is read as \
             the keyword, not as this binding. Use another name (e.g. '{name}_1' or 'my_{name}').",
            line = loc.line,
            col = loc.column,
        ))
    }

    /// True when the statement-leading keyword (`test`, `module`, `use`, `from`, `alias`) is
    /// itself the binding name of a bare assignment (`module = 30`, `test: 1`, `use.gain`).
    fn keyword_is_binding_name(&self) -> bool {
        matches!(
            self.peek_ahead(1).token_type,
            TokenType::Assign | TokenType::Colon | TokenType::Dot
        )
    }

    pub(crate) fn parse_statement_group(&mut self) -> Result<Vec<Statement>, String> {
        let mut results = Vec::new();
        let mut allow_unused = false;
        while self.check(&TokenType::SymbolTag)
            && self.peek().value.as_str() == "#"
            && self.peek_ahead(1).token_type == TokenType::LBracket
        {
            self.advance(); // `#`
            self.advance(); // `[`
            while !self.check(&TokenType::RBracket) && !self.is_at_end() {
                let tok = self.advance();
                if tok.value.eq_ignore_ascii_case("unused")
                    || tok.value.eq_ignore_ascii_case("allow_unused")
                {
                    allow_unused = true;
                }
            }
            if self.check(&TokenType::RBracket) {
                self.advance();
            }
        }

        if self.check(&TokenType::Ident)
            && (self.peek().value.eq_ignore_ascii_case(KW_EXPORT)
                || self.peek().value.eq_ignore_ascii_case(KW_PUB))
        {
            self.advance(); // consume `export` / `pub`
            if self.check(&TokenType::LBrace) {
                return self.parse_export_brace_list();
            }
        }

        if self.is_harmony_statement_start() {
            results.push(self.parse_harmony_statement()?);
            return Ok(results);
        }

        if self.is_song_block_start() {
            results.push(self.parse_song_block()?);
            return Ok(results);
        }

        if self.is_mix_block_start() {
            results.push(self.parse_mix_block()?);
            return Ok(results);
        }

        if self.is_live_block_start() {
            results.push(self.parse_live_block()?);
            return Ok(results);
        }

        if (self.check(&TokenType::Test)
            || (self.check(&TokenType::Ident) && self.peek().value.eq_ignore_ascii_case(KW_TEST)))
            && !self.keyword_is_binding_name()
        {
            results.push(self.parse_test_block()?);
            return Ok(results);
        }

        if (self.check(&TokenType::Module)
            || (self.check(&TokenType::Ident) && self.peek().value.eq_ignore_ascii_case(KW_MODULE)))
            && !self.keyword_is_binding_name()
        {
            results.push(self.parse_module_def()?);
            return Ok(results);
        }

        if (self.check(&TokenType::Use)
            || (self.check(&TokenType::Ident)
                && (self.peek().value.eq_ignore_ascii_case(KW_USE)
                    || self.peek().value.eq_ignore_ascii_case(KW_IMPORT))))
            && !self.keyword_is_binding_name()
        {
            results.push(self.parse_use_statement()?);
            self.has_imports = true;
            return Ok(results);
        }

        if (self.check(&TokenType::From)
            || (self.check(&TokenType::Ident) && self.peek().value.eq_ignore_ascii_case(KW_FROM)))
            && !self.keyword_is_binding_name()
        {
            results.push(self.parse_from_import_statement()?);
            self.has_imports = true;
            return Ok(results);
        }

        if ((self.check(&TokenType::Alias)
            || (self.check(&TokenType::Ident) && self.peek().value.eq_ignore_ascii_case(KW_ALIAS)))
            && !self.keyword_is_binding_name())
            || (self.check(&TokenType::Ident)
                && self.peek().value.len() > KW_ALIAS.len()
                && self.peek().value[..KW_ALIAS.len()].eq_ignore_ascii_case(KW_ALIAS)
                && self.peek().value.as_bytes()[KW_ALIAS.len()] == b'#')
        {
            results.push(self.parse_alias_directive()?);
            return Ok(results);
        }

        if self.is_identifier_like()
            && self.peek_ahead(1).token_type == TokenType::Assign
            && self.peek_ahead(2).token_type == TokenType::Ident
            && self.peek_ahead(2).value.eq_ignore_ascii_case("kit")
            && self.peek_ahead(3).token_type == TokenType::LBrace
        {
            return self.parse_scoped_kit_binding();
        }

        if self.check(&TokenType::Ident)
            && self.peek().value.eq_ignore_ascii_case("kit")
            && matches!(
                self.peek_ahead(1).token_type,
                TokenType::Ident | TokenType::Note
            )
            && self.peek_ahead(2).token_type == TokenType::Assign
            && self.peek_ahead(3).token_type == TokenType::LBrace
        {
            results.push(self.parse_kit_def()?);
            return Ok(results);
        }

        if self.check(&TokenType::Ident)
            && self.peek().value.eq_ignore_ascii_case("kit")
            && (matches!(
                self.peek_ahead(1).token_type,
                TokenType::LBrace | TokenType::SymbolTag
            ) || (self.peek_ahead(1).token_type == TokenType::Ident
                && self.peek_ahead(2).token_type == TokenType::LBrace))
        {
            return self.parse_kit_block();
        }

        // `preset Name = <chain>` (SPEC §0.7). Decoupled from the old `preset:`/kit alias: a
        // `preset` followed by a name token introduces a first-class preset definition.
        if self.check(&TokenType::Ident)
            && self.peek().value.eq_ignore_ascii_case(KW_PRESET)
            && matches!(
                self.peek_ahead(1).token_type,
                TokenType::Ident | TokenType::Note
            )
        {
            results.push(self.parse_preset_def()?);
            return Ok(results);
        }

        // `macro name = <transform>` (SPEC §0.7).
        if self.check(&TokenType::Ident)
            && self.peek().value.eq_ignore_ascii_case(KW_MACRO)
            && Self::is_identifier_like_token(&self.peek_ahead(1).token_type)
        {
            results.push(self.parse_macro_def()?);
            return Ok(results);
        }

        if (self.check(&TokenType::Bpm)
            || self.check(&TokenType::Root)
            || self.check(&TokenType::Scale)
            || (self.check(&TokenType::Ident)
                && GLOBAL_SETTING_KEYWORDS
                    .iter()
                    .any(|k| self.peek().value.eq_ignore_ascii_case(k))))
            && !matches!(
                self.peek_ahead(1).token_type,
                TokenType::Dot | TokenType::Pipe | TokenType::PipeRev | TokenType::SumPipe
            )
            && (!self.peek().value.eq_ignore_ascii_case("kit")
                || matches!(
                    self.peek_ahead(1).token_type,
                    TokenType::Colon | TokenType::Assign
                ))
            && !(self.peek_ahead(1).token_type == TokenType::Assign
                && self.peek_ahead(2).token_type == TokenType::Ident
                && matches!(
                    self.peek_ahead(3).token_type,
                    TokenType::LParen | TokenType::LBrace
                ))
        {
            results.push(self.parse_global_setting()?);
            return Ok(results);
        }

        if (self.check(&TokenType::Synth)
            || (self.check(&TokenType::Ident)
                && (self.peek().value.eq_ignore_ascii_case(KW_SYNTH)
                    || self.peek().value.eq_ignore_ascii_case("synthdef")
                    || self.peek().value.eq_ignore_ascii_case(KW_VOICE))))
            && (self.peek_ahead(1).token_type == TokenType::Ident
                || self.peek_ahead(1).token_type == TokenType::Note)
            && matches!(
                self.peek_ahead(2).token_type,
                TokenType::LParen | TokenType::LBrace
            )
        {
            results.push(self.parse_synth_def()?);
            return Ok(results);
        }

        // Check for drums/drumkit block: `drums { ... }` or `drums #preset { ... }`
        if self.check(&TokenType::Ident)
            && matches!(self.peek().value.as_str(), "drums" | "drumkit")
            && (self.peek_ahead(1).token_type == TokenType::LBrace
                || self.peek_ahead(1).token_type == TokenType::SymbolTag)
        {
            return self.parse_drums_block();
        }

        if self.check(&TokenType::Let)
            || self.check(&TokenType::Const)
            || ((self.check(&TokenType::Synth)
                || self.check(&TokenType::Filter)
                || self.check(&TokenType::Effect)
                || self.check(&TokenType::Sample)
                || self.check(&TokenType::Plugin)
                || self.check(&TokenType::Seq)
                || self.check(&TokenType::Mod)
                || (self.check(&TokenType::Ident)
                    && matches!(
                        self.peek().value.as_str(),
                        "drums" | "drum" | "drumkit" | "fx" | "inst" | "instrument" | "plugin"
                    )))
                && matches!(
                    self.peek_ahead(1).token_type,
                    TokenType::Ident
                        | TokenType::Colon
                        | TokenType::Note
                        | TokenType::RomanNum
                        | TokenType::Synth
                        | TokenType::Filter
                        | TokenType::Effect
                        | TokenType::Sample
                        | TokenType::Plugin
                ))
        {
            let mut decls = self.parse_declaration_group()?;
            self.record_declaration_metadata(&decls);
            if allow_unused {
                for stmt in &mut decls {
                    if let Statement::Declaration { kind, .. } = stmt {
                        *kind = alloc::format!("allow_unused:{kind}");
                    }
                }
            }
            return Ok(decls);
        }

        if self.check(&TokenType::Fn) {
            let saved_db = self.db_const_bindings.clone();
            let saved_const = self.const_value_bindings.clone();
            let saved_non_scalar = self.non_scalar_bindings.clone();
            let fn_res = self.parse_function_def();
            self.db_const_bindings = saved_db;
            self.const_value_bindings = saved_const;
            self.non_scalar_bindings = saved_non_scalar;
            let fn_stmt = fn_res?;
            if let Statement::FunctionDef { ref name, .. } = fn_stmt {
                self.db_const_bindings.remove(name.as_str());
                self.const_value_bindings.remove(name.as_str());
                self.non_scalar_bindings.insert(name.clone());
            }
            results.push(fn_stmt);
            return Ok(results);
        }

        if self.check(&TokenType::Return) {
            let ret_tok = self.advance();
            let value = if self.check(&TokenType::Semicolon) || self.is_at_end() {
                None
            } else {
                Some(self.parse_expression()?)
            };
            self.match_semicolon();
            results.push(Statement::Return {
                value,
                loc: ret_tok.start,
            });
            return Ok(results);
        }

        if self.check(&TokenType::Loop) && self.peek_ahead(1).token_type == TokenType::LParen {
            results.push(self.parse_loop_statement()?);
            return Ok(results);
        }

        if self.check(&TokenType::Every) && self.peek_ahead(1).token_type != TokenType::Dot {
            results.push(self.parse_every_statement()?);
            return Ok(results);
        }

        if (self.check(&TokenType::Section)
            && !matches!(
                self.peek_ahead(1).token_type,
                TokenType::Assign
                    | TokenType::Dot
                    | TokenType::Colon
                    | TokenType::Pipe
                    | TokenType::PipeRev
                    | TokenType::SumPipe
                    | TokenType::Arrow
            ))
            || self.check(&TokenType::At)
            || (self.check(&TokenType::SymbolTag)
                && matches!(
                    self.peek_ahead(1).token_type,
                    TokenType::LParen | TokenType::LBrace | TokenType::Number | TokenType::PipeRev
                ))
            || (self.check(&TokenType::String)
                && (self.peek_ahead(1).token_type == TokenType::LParen
                    || self.peek_ahead(1).token_type == TokenType::LBrace))
            || (self.check(&TokenType::Ident)
                && SECTION_KEYWORDS.contains(&self.peek().value.as_str())
                && !matches!(
                    self.peek_ahead(1).token_type,
                    TokenType::Assign | TokenType::Dot | TokenType::Colon
                ))
        {
            self.section_depth += 1;
            let sec_res = self.parse_section_or_timing_block();
            self.section_depth -= 1;
            results.push(sec_res?);
            return Ok(results);
        }

        if self.check(&TokenType::LBrace) {
            self.advance();
            let mut body = Vec::new();
            while !self.check(&TokenType::RBrace) && !self.is_at_end() {
                body.extend(self.parse_statement_group()?);
            }
            self.consume(&TokenType::RBrace, "Expected '}' after block")?;
            self.match_semicolon();
            return Ok(body);
        }

        let mut expr = self.parse_expression()?;
        if matches!(expr, Expression::Sweep { .. })
            && let Some((obj, prop, m_loc)) = self
                .peel_signed_member_from_sweep_leaf(&mut expr)
                .or_else(|| self.peel_single_arg_method_from_sweep_leaf(&mut expr))
        {
            expr = Expression::MethodCall {
                object: obj,
                method: prop,
                args: vec![expr],
                named_args: None,
                loc: m_loc,
            };
        }

        let is_bare_track_pattern = self.is_bare_track_pattern_start(&expr);

        if is_bare_track_pattern {
            let loc = expr.location().clone();
            let target_for_lyric = expr.clone();
            let (mut trailing_args, mut named_opt) =
                self.parse_same_line_trailing_args(loc.line)?;
            let mut outer_fx_calls: Vec<UnwoundFxCall> = Vec::new();
            if let Some(first_arg) = trailing_args.first_mut() {
                Self::unwind_node_fx_from_pattern_arg(first_arg, &mut outer_fx_calls);
            }
            self.attach_trailing_lyric_if_present(
                &target_for_lyric,
                &mut trailing_args,
                &mut named_opt,
            );
            expr = Expression::MethodCall {
                object: Box::new(expr),
                method: "play".to_string(),
                args: trailing_args,
                named_args: named_opt,
                loc,
            };
            for (fx_method, fx_args, fx_named, fx_loc) in outer_fx_calls {
                expr = Expression::MethodCall {
                    object: Box::new(expr),
                    method: fx_method,
                    args: fx_args,
                    named_args: fx_named,
                    loc: fx_loc,
                };
            }
        } else if let Expression::MemberAccess {
            object,
            property,
            loc: m_loc,
        } = &expr
            && !self.is_at_end()
            && self.peek().start.line == m_loc.line
            && !matches!(
                self.peek().token_type,
                TokenType::Semicolon
                    | TokenType::RBrace
                    | TokenType::Pipe
                    | TokenType::PipeRev
                    | TokenType::SumPipe
                    | TokenType::Arrow
                    | TokenType::Assign
                    | TokenType::Colon
            )
            && (!crate::evaluator::constants::is_zero_arg_property_macro(
                &property.to_ascii_lowercase(),
            ) || (self.is_identifier_like()
                && self.peek_ahead(1).token_type == TokenType::Colon))
        {
            let obj_clone = object.clone();
            let prop_clone = property.clone();
            let loc_clone = m_loc.clone();
            let (mut trailing_args, named_opt) =
                self.parse_same_line_trailing_args(loc_clone.line)?;
            self.check_removed_parenless_member_juxtaposition(
                &prop_clone,
                &trailing_args,
                named_opt.as_ref(),
                &loc_clone,
            );
            let mut outer_fx_calls: Vec<UnwoundFxCall> = Vec::new();
            if is_pattern_setter_method(&prop_clone)
                && let Some(first_arg) = trailing_args.first_mut()
            {
                Self::unwind_node_fx_from_pattern_arg(first_arg, &mut outer_fx_calls);
            }
            expr = Expression::MethodCall {
                object: obj_clone,
                method: prop_clone,
                args: trailing_args,
                named_args: named_opt,
                loc: loc_clone,
            };
            for (fx_method, fx_args, fx_named, fx_loc) in outer_fx_calls {
                expr = Expression::MethodCall {
                    object: Box::new(expr),
                    method: fx_method,
                    args: fx_args,
                    named_args: fx_named,
                    loc: fx_loc,
                };
            }
        } else if matches!(expr, Expression::Identifier { .. })
            && self.has_same_line_ramp_ahead(expr.location().line)
        {
            let loc = expr.location().clone();
            let (trailing_args, _named_opt) = self.parse_same_line_trailing_args(loc.line)?;
            if let Some(sweep_val) = trailing_args.into_iter().next()
                && matches!(sweep_val, Expression::Sweep { .. })
            {
                self.match_semicolon();
                results.push(Statement::Assignment {
                    target: expr,
                    value: sweep_val,
                    loc,
                });
                return Ok(results);
            }
        }

        if self.check(&TokenType::LBrace) && self.peek().start.line == self.previous().end.line {
            self.advance();
            let mut body = Vec::new();
            while !self.check(&TokenType::RBrace) && !self.is_at_end() {
                body.extend(self.parse_statement_group()?);
            }
            self.consume(&TokenType::RBrace, "Expected '}' after block")?;
            self.match_semicolon();

            let loc = expr.location().clone();
            if let Expression::StringLiteral { ref value, .. } = expr {
                let slug = Self::slugify_section_label(value);
                let sug = alloc::format!("#{slug} 4bars {{ ... }}");
                self.push_removed_literal_diag(
                    alloc::format!(
                        "RemovedSpelling: string section header '\"{value}\"' is removed per SPEC.md Appendix B; use '{sug}' instead."
                    ),
                    loc.line,
                    loc.column,
                    sug,
                );
                results.push(Statement::ExpressionStatement {
                    expression: Expression::FunctionCall {
                        callee: KW_SECTION.to_string(),
                        args: vec![
                            expr.clone(),
                            Expression::Block {
                                statements: body,
                                loc: loc.clone(),
                            },
                        ],
                        named_args: None,
                        loc: loc.clone(),
                    },
                    loc,
                });
            } else {
                results.push(Statement::LoopStatement {
                    duration: expr,
                    body,
                    loc,
                });
            }
            return Ok(results);
        }

        let prev_end_line = self.previous().end.line;
        if self.check(&TokenType::Pipe)
            || (self.check(&TokenType::PipeRev) && self.peek().start.line == prev_end_line)
            || self.check(&TokenType::SumPipe)
            || self.check(&TokenType::Arrow)
        {
            let mut hops = Vec::new();
            let mut current_source = expr.clone();
            let mut first_op = String::from(">");

            while self.check(&TokenType::Pipe)
                || (self.check(&TokenType::PipeRev)
                    && self.peek().start.line == self.previous().end.line)
                || self.check(&TokenType::SumPipe)
                || self.check(&TokenType::Arrow)
            {
                let op_token = self.advance();
                let is_double_gt = op_token.token_type == TokenType::Pipe
                    && op_token.end.offset.saturating_sub(op_token.start.offset) == 2
                    && op_token.value.as_str() == ">";
                let op = if is_double_gt {
                    String::from(">>")
                } else {
                    op_token.value.to_string()
                };
                if hops.is_empty() {
                    first_op.clone_from(&op);
                }
                let dest = self.parse_expression()?;
                hops.push(PipeHop {
                    source: current_source,
                    operator: op,
                    destination: dest.clone(),
                });
                current_source = dest;
            }
            self.match_semicolon();

            let loc = expr.location().clone();
            let last_dest = hops
                .last()
                .map_or_else(|| expr.clone(), |h| h.destination.clone());

            results.push(Statement::PipeStatement {
                source: expr,
                operator: first_op,
                destination: last_dest,
                chain: hops,
                loc,
            });
            return Ok(results);
        }

        if self.match_token(&[TokenType::Assign])
            || (self.match_token(&[TokenType::Colon])
                && matches!(
                    expr,
                    Expression::Identifier { .. } | Expression::MemberAccess { .. }
                ))
        {
            match &expr {
                Expression::NoteLiteral { note, loc, .. } => {
                    Self::reject_musical_binding_name(
                        &Token {
                            token_type: TokenType::Note,
                            value: CompactIdent::new(note),
                            num_value: None,
                            unit: None,
                            start: loc.clone(),
                            end: loc.clone(),
                        },
                        "binding",
                    )?;
                }
                Expression::RomanNumeral { numeral, loc, .. } => {
                    Self::reject_musical_binding_name(
                        &Token {
                            token_type: TokenType::RomanNum,
                            value: CompactIdent::new(numeral),
                            num_value: None,
                            unit: None,
                            start: loc.clone(),
                            end: loc.clone(),
                        },
                        "binding",
                    )?;
                }
                Expression::Identifier { name, loc } => {
                    Self::reject_musical_binding_name(
                        &Token {
                            token_type: TokenType::Ident,
                            value: name.clone(),
                            num_value: None,
                            unit: None,
                            start: loc.clone(),
                            end: loc.clone(),
                        },
                        "binding",
                    )?;
                    Self::reject_keyword_binding_name(name.as_str(), loc)?;
                }
                _ => {}
            }
            let prev_member_rhs = self.assign_member_rhs_depth;
            if matches!(expr, Expression::MemberAccess { .. }) {
                self.assign_member_rhs_depth += 1;
            }
            self.paren_depth += 1;
            let value_res = self.parse_expression();
            self.paren_depth -= 1;
            self.assign_member_rhs_depth = prev_member_rhs;
            let value = value_res?;
            let loc = expr.location().clone();
            self.record_assignment_rhs_metadata(&expr, &value);
            let trailing_pipe = if matches!(expr, Expression::Identifier { .. }) {
                self.try_parse_assignment_trailing_pipe(&expr)?
            } else {
                None
            };
            self.match_semicolon();
            results.push(Statement::Assignment {
                target: expr,
                value,
                loc,
            });
            if let Some(pipe_stmt) = trailing_pipe {
                results.push(pipe_stmt);
            }
            return Ok(results);
        }

        self.match_semicolon();
        let loc = expr.location().clone();
        results.push(Statement::ExpressionStatement {
            expression: expr,
            loc,
        });
        Ok(results)
    }

    pub(crate) fn slugify_section_label(raw: &str) -> String {
        let mut slug = String::new();
        let mut last_underscore = false;
        for ch in raw.trim().trim_start_matches('#').chars() {
            if ch.is_ascii_alphanumeric() {
                slug.push(ch.to_ascii_lowercase());
                last_underscore = false;
            } else if !slug.is_empty() && !last_underscore {
                slug.push('_');
                last_underscore = true;
            }
        }
        while slug.ends_with('_') {
            slug.pop();
        }
        if slug.is_empty() {
            String::from("verse")
        } else {
            slug
        }
    }
}

pub(crate) mod declarations;
pub(crate) mod expressions;
pub(crate) mod harmony_and_lyrics;
pub(crate) mod imports_and_modules;
pub(crate) mod literals;
pub(crate) mod patterns;
pub(crate) mod scoped_kits;
pub(crate) mod statements;
mod sweep_helpers;
pub use self::literals::{parse_script, parse_script_lenient};

#[cfg(test)]
mod tests;
