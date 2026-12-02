//! High-performance Lexer for `Tona`.
//! Uses structured token constants with zero inline hardcoded strings.

use alloc::{
    string::{String, ToString},
    vec::Vec,
};

use crate::{
    theory::parse_note,
    types::{CompactIdent, Diagnostic, SourceLocation, Token, TokenType},
};

pub mod constants {
    // Canonical pipe and routing operators
    pub const OP_PIPE: &str = ">";
    pub const OP_PIPE_REV: &str = "<";
    pub const OP_PIPE_SUM: &str = "<+>";
    pub const OP_ARROW: &str = "->";
    pub const OP_FAT_ARROW: &str = "=>";

    // Punctuation and arithmetic operators
    pub const OP_ASSIGN: &str = "=";
    pub const OP_COLON: &str = ":";
    pub const OP_SEMICOLON: &str = ";";
    pub const OP_COMMA: &str = ",";
    pub const OP_DOT: &str = ".";
    pub const OP_PLUS: &str = "+";
    pub const OP_MINUS: &str = "-";
    pub const OP_STAR: &str = "*";
    pub const OP_SLASH: &str = "/";
    pub const OP_PERCENT: &str = "%";
    pub const OP_LPAREN: &str = "(";
    pub const OP_RPAREN: &str = ")";
    pub const OP_LBRACE: &str = "{";
    pub const OP_RBRACE: &str = "}";
    pub const OP_LBRACKET: &str = "[";
    pub const OP_RBRACKET: &str = "]";

    // Short-circuit logical operators
    pub const OP_LOGICAL_AND: &str = "&&";
    pub const OP_LOGICAL_OR: &str = "||";

    // Keywords
    pub const KW_BPM: &str = "bpm";
    pub const KW_ROOT: &str = "root";
    pub const KW_SCALE: &str = "scale";
    pub const KW_SYNTH: &str = "synth";
    pub const KW_FILTER: &str = "filter";
    pub const KW_EFFECT: &str = "effect";
    pub const KW_SAMPLE: &str = "sample";
    pub const KW_SECTION: &str = "section";
    pub const KW_SEC: &str = "sec";
    pub const KW_SEQ: &str = "seq";
    pub const KW_MOD: &str = "mod";
    pub const KW_FN: &str = "fn";
    pub const KW_RETURN: &str = "return";
    pub const KW_LET: &str = "let";
    pub const KW_CONST: &str = "const";
    pub const KW_LOOP: &str = "loop";
    pub const KW_EVERY: &str = "every";
    pub const KW_SWING: &str = "swing";
    pub const KW_GROOVE: &str = "groove";
    pub const KW_KIT: &str = "kit";
    pub const KW_DRUMS: &str = "drums";
    pub const KW_DRUMKIT: &str = "drumkit";
    pub const KW_METER: &str = "meter";
    pub const KW_CUE: &str = "cue";
    pub const KW_FOCUS: &str = "focus";
    pub const KW_PLAY: &str = "play";
    pub const KW_ARRANGE: &str = "arrange";
    pub const KW_AT: &str = "at";
    pub const KW_PLUGIN: &str = "plugin";

    // Section / arrangement aliases
    pub const KW_VERSE: &str = "verse";
    pub const KW_CHORUS: &str = "chorus";
    pub const KW_DROP: &str = "drop";
    pub const KW_INTRO: &str = "intro";
    pub const KW_OUTRO: &str = "outro";
    pub const KW_BRIDGE: &str = "bridge";
    pub const KW_BREAKDOWN: &str = "breakdown";
    pub const KW_BUILD: &str = "build";
    pub const KW_SECT: &str = "sect";
    pub const KW_PART: &str = "part";
    pub const KW_SCENE: &str = "scene";
    pub const KW_BLOCK: &str = "block";
    pub const KW_DOUBLE_TIME: &str = "double_time";
    pub const KW_HALF_TIME: &str = "half_time";
    pub const KW_FAST: &str = "fast";
    pub const KW_SLOW: &str = "slow";
    pub const KW_SPEED: &str = "speed";
    pub const KW_MAYBE: &str = "maybe";
    pub const KW_LAST: &str = "last";
    pub const KW_PICKUP: &str = "pickup";

    // Global setting keywords
    pub const KW_TIME_SIG: &str = "time_sig";
    pub const KW_TIME_SIGNATURE: &str = "time_signature";
    pub const KW_GENRE: &str = "genre";
    pub const KW_TEMPLATE: &str = "template";
    pub const KW_PRESET: &str = "preset";
    /// `macro name = <transform>` definition keyword (SPEC §0.7). A `macro` binds an
    /// UNEVALUATED expression that is expanded at each use site (re-rolling RNG per use).
    pub const KW_MACRO: &str = "macro";
    pub const KW_ACTIVE: &str = "active";
    pub const KW_SOLO_SECTION: &str = "solo_section";
    pub const KW_TIMELINE: &str = "timeline";
    pub const KW_ARRANGEMENT: &str = "arrangement";
    pub const KW_VOICE: &str = "voice";
    pub const KW_TEMPO: &str = "tempo";
    pub const KW_KEY: &str = "key";
    pub const KW_PERFORM: &str = "perform";
    pub const KW_SONG: &str = "song";
    pub const KW_LIVE: &str = "live";
    pub const KW_ENTRY: &str = "entry";

    // Modules, imports, aliases, and sample pack keywords
    pub const KW_MODULE: &str = "module";
    pub const KW_USE: &str = "use";
    pub const KW_IMPORT: &str = "import";
    pub const KW_EXPORT: &str = "export";
    pub const KW_PUB: &str = "pub";
    pub const KW_ALIAS: &str = "alias";
    pub const KW_FROM: &str = "from";
    pub const KW_AS: &str = "as";
    pub const KW_SAMPLE_PACK: &str = "sample_pack";

    // Testing and assertion keywords
    /// `test "name" { ... }` in-language test block keyword.
    pub const KW_TEST: &str = "test";
    /// `assert(cond, [msg])` assertion keyword.
    pub const KW_ASSERT: &str = "assert";

    // Auto mix/master opt-out directives (M4). Both are generic global settings taking a
    // bare-identifier value, so they need no dedicated `TokenType` (they lex as `Ident` and
    // are routed to `parse_global_setting` via `GLOBAL_SETTING_KEYWORDS`, exactly like
    // `genre:`/`time_sig:`).
    /// `automix: off` — disable the WHOLE auto mix/master interpose.
    ///
    /// Falls back to pre-automix behaviour: no auto role-gain, no auto Mixer, no auto
    /// `MasterBus` tonal mastering. Signal-hygiene DC-block + the final true-peak safety
    /// clamp stay active.
    pub const KW_AUTOMIX: &str = "automix";
    /// `mastering: raw` — disable ONLY the tonal `MasterBus` mastering (EQ/comp/limiter)
    /// while keeping the mix interpose, role gains, DC-block and true-peak safety clamp.
    pub const KW_MASTERING: &str = "mastering";
    /// `tuning: <hz | #preset>` — global A4 tuning reference frequency directive (`M9.3`).
    pub const KW_TUNING: &str = "tuning";
    /// `seed: <int>` — deterministic RNG seed for generative/probabilistic patterns (`SPEC.md` §4).
    pub const KW_SEED: &str = "seed";

    /// Directive value meaning "disabled" (`automix: off`).
    pub const DIRECTIVE_VALUE_OFF: &str = "off";
    /// Directive value meaning "enabled" (`automix: on`, the implicit default).
    pub const DIRECTIVE_VALUE_ON: &str = "on";
    /// Directive value selecting the un-mastered signal path (`mastering: raw`).
    pub const DIRECTIVE_VALUE_RAW: &str = "raw";

    /// Keywords that begin global settings (e.g. `bpm: 128`).
    pub const GLOBAL_SETTING_KEYWORDS: &[&str] = &[
        KW_BPM,
        KW_TEMPO,
        KW_KEY,
        KW_ROOT,
        KW_SCALE,
        KW_METER,
        KW_TIME_SIG,
        KW_TIME_SIGNATURE,
        KW_KIT,
        KW_GENRE,
        KW_TEMPLATE,
        KW_FOCUS,
        KW_PLAY,
        KW_ACTIVE,
        KW_SOLO_SECTION,
        KW_ARRANGE,
        KW_TIMELINE,
        KW_CUE,
        KW_ENTRY,
        KW_LOOP,
        KW_GROOVE,
        KW_SWING,
        KW_AUTOMIX,
        KW_MASTERING,
        KW_TUNING,
        KW_SEED,
        "limiter_ceiling",
    ];

    /// Keywords that start section / arrangement blocks.
    pub const SECTION_KEYWORDS: &[&str] = &[
        KW_AT,
        KW_SECTION,
        KW_SECT,
        KW_PART,
        KW_SCENE,
        KW_BLOCK,
        KW_VERSE,
        KW_DROP,
        KW_INTRO,
        KW_OUTRO,
        KW_BRIDGE,
        KW_BREAKDOWN,
        KW_BUILD,
        KW_ARRANGEMENT,
        KW_PERFORM,
        KW_SONG,
        KW_LIVE,
        KW_DOUBLE_TIME,
        KW_HALF_TIME,
        KW_FAST,
        KW_SLOW,
        KW_SPEED,
        KW_MAYBE,
        KW_LAST,
        KW_PICKUP,
    ];

    /// Section names that auto-create a string-literal section label.
    pub const SECTION_NAME_KEYWORDS: &[&str] = &[
        KW_VERSE,
        KW_DROP,
        KW_INTRO,
        KW_OUTRO,
        KW_BRIDGE,
        KW_BREAKDOWN,
        KW_BUILD,
    ];

    // Unit strings
    pub const UNIT_MIDI: &str = "midi";
}

/// Short-circuit logical operators (`&&`, `||`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogicalOperator {
    And,
    Or,
}

impl LogicalOperator {
    /// Canonical source spelling.
    #[must_use]
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::And => constants::OP_LOGICAL_AND,
            Self::Or => constants::OP_LOGICAL_OR,
        }
    }

    /// Parses a binary-expression operator; `None` for every non-logical operator.
    #[must_use]
    pub fn from_symbol(symbol: &str) -> Option<Self> {
        [Self::And, Self::Or]
            .into_iter()
            .find(|operator| operator.symbol() == symbol)
    }
}

use constants::{
    KW_ALIAS, KW_AS, KW_ASSERT, KW_BPM, KW_CONST, KW_EFFECT, KW_EVERY, KW_FILTER, KW_FN, KW_FROM,
    KW_IMPORT, KW_LET, KW_LOOP, KW_MOD, KW_MODULE, KW_PLUGIN, KW_RETURN, KW_ROOT, KW_SAMPLE,
    KW_SAMPLE_PACK, KW_SCALE, KW_SECTION, KW_SEQ, KW_SYNTH, KW_TEST, KW_USE, OP_ARROW, OP_ASSIGN,
    OP_COLON, OP_COMMA, OP_DOT, OP_LBRACE, OP_LBRACKET, OP_LOGICAL_AND, OP_LOGICAL_OR, OP_LPAREN,
    OP_MINUS, OP_PERCENT, OP_PIPE, OP_PIPE_REV, OP_PIPE_SUM, OP_PLUS, OP_RBRACE, OP_RBRACKET,
    OP_RPAREN, OP_SEMICOLON, OP_SLASH, OP_STAR, UNIT_MIDI,
};

#[derive(Debug)]
pub struct Lexer<'a> {
    source: &'a str,
    chars: Vec<(usize, char)>,
    cursor: usize,
    line: usize,
    column: usize,
    bracket_depth: usize,
    /// Diagnostics (warnings) collected during tokenization.
    pub diagnostics: Vec<Diagnostic>,
}

impl<'a> Lexer<'a> {
    #[must_use]
    pub fn new(source: &'a str) -> Self {
        let chars: Vec<(usize, char)> = source.char_indices().collect();
        Self {
            source,
            chars,
            cursor: 0,
            line: 1,
            column: 1,
            bracket_depth: 0,
            diagnostics: Vec::new(),
        }
    }

    /// Tokenizes the entire source into a token stream.
    ///
    /// # Errors
    ///
    /// Returns an error message string if the source contains a character or construct that
    /// cannot be lexed.
    pub fn tokenize(&mut self) -> Result<Vec<Token>, String> {
        let mut tokens = Vec::new();

        while !self.is_at_end() {
            self.skip_whitespace_and_comments();
            if self.is_at_end() {
                break;
            }

            let start_loc = self.current_loc();
            let token = self.scan_token(start_loc)?;
            tokens.push(token);
        }

        let eof_loc = self.current_loc();
        tokens.push(Token {
            token_type: TokenType::Eof,
            value: CompactIdent::empty(),
            num_value: None,
            unit: None,
            start: eof_loc.clone(),
            end: eof_loc,
        });

        Ok(tokens)
    }

    fn scan_token(&mut self, start_loc: SourceLocation) -> Result<Token, String> {
        let ch = self.advance();

        match ch {
            '>' if self.peek() == Some('=') => {
                self.advance();
                Ok(self.make_token(TokenType::GreaterEqual, ">=", start_loc))
            }
            '|' if self.peek() == Some('>') => {
                self.advance();
                let mut diag = Diagnostic::new(
                    "RemovedSpelling: '|>' pipe operator is removed per SPEC.md Appendix B; use method chains (e.g. '.reverb(0.3)') instead.",
                    start_loc.line,
                    start_loc.column,
                    crate::types::constants::SEVERITY_ERROR,
                )
                .with_code(crate::types::DiagnosticCode::RemovedSpelling);
                diag.suggestion = Some(".reverb(...)".into());
                diag.help = Some("use method chains (e.g. '.reverb(0.3)')".into());
                self.diagnostics.push(diag);
                Ok(self.make_token(TokenType::Pipe, OP_PIPE, start_loc))
            }
            '>' if self.peek() == Some('>') => {
                self.advance();
                Ok(self.make_token(TokenType::Pipe, OP_PIPE, start_loc))
            }
            '>' => Ok(self.make_token(TokenType::Pipe, OP_PIPE, start_loc)),
            '<' if self.peek() == Some('=') => {
                self.advance();
                Ok(self.make_token(TokenType::LessEqual, "<=", start_loc))
            }
            '<' if self.peek() == Some('+') && self.peek_ahead(1) == Some('>') => {
                self.advance();
                self.advance();
                let mut diag = Diagnostic::new(
                    "RemovedSpelling: '<+>' operator is removed per SPEC.md Appendix B; use 'Bus(...)' instead.",
                    start_loc.line,
                    start_loc.column,
                    crate::types::constants::SEVERITY_ERROR,
                )
                .with_code(crate::types::DiagnosticCode::RemovedSpelling);
                diag.suggestion = Some("Bus(...)".into());
                diag.help = Some("use 'Bus(...)'".into());
                self.diagnostics.push(diag);
                Ok(self.make_token(TokenType::SumPipe, OP_PIPE_SUM, start_loc))
            }
            '<' if self.peek() == Some('~') => {
                self.advance();
                let mut diag = Diagnostic::new(
                    "RemovedSpelling: '<~' operator is removed per SPEC.md Appendix B; use method chains instead.",
                    start_loc.line,
                    start_loc.column,
                    crate::types::constants::SEVERITY_ERROR,
                )
                .with_code(crate::types::DiagnosticCode::RemovedSpelling);
                diag.suggestion = Some("method chains".into());
                diag.help = Some("use method chains".into());
                self.diagnostics.push(diag);
                Ok(self.make_token(TokenType::PipeRev, OP_PIPE_REV, start_loc))
            }
            '<' => Ok(self.make_token(TokenType::PipeRev, OP_PIPE_REV, start_loc)),
            '-' => {
                if self.peek() == Some('>') {
                    self.advance();
                    Ok(self.make_token(TokenType::Arrow, OP_ARROW, start_loc))
                } else {
                    Ok(self.make_token(TokenType::Minus, OP_MINUS, start_loc))
                }
            }
            '=' if self.peek() == Some('=') => {
                self.advance();
                Ok(self.make_token(TokenType::EqualEqual, "==", start_loc))
            }
            '=' if self.peek() == Some('>') => {
                self.advance();
                Ok(self.make_token(TokenType::FatArrow, constants::OP_FAT_ARROW, start_loc))
            }
            '=' => Ok(self.make_token(TokenType::Assign, OP_ASSIGN, start_loc)),
            '!' if self.peek() == Some('=') => {
                self.advance();
                Ok(self.make_token(TokenType::NotEqual, "!=", start_loc))
            }
            '!' => Ok(self.make_token(TokenType::Exclamation, "!", start_loc)),
            ':' => Ok(self.make_token(TokenType::Colon, OP_COLON, start_loc)),
            ';' => Ok(self.make_token(TokenType::Semicolon, OP_SEMICOLON, start_loc)),
            ',' => Ok(self.make_token(TokenType::Comma, OP_COMMA, start_loc)),
            '.' if self.peek() == Some('.') => {
                self.advance();
                Ok(self.make_token(TokenType::DotDot, "..", start_loc))
            }
            '.' => Ok(self.make_token(TokenType::Dot, OP_DOT, start_loc)),
            '+' => Ok(self.make_token(TokenType::Plus, OP_PLUS, start_loc)),
            '*' => Ok(self.make_token(TokenType::Star, OP_STAR, start_loc)),
            '/' => Ok(self.make_token(TokenType::Slash, OP_SLASH, start_loc)),
            '%' => Ok(self.make_token(TokenType::Percent, OP_PERCENT, start_loc)),
            '(' => Ok(self.make_token(TokenType::LParen, OP_LPAREN, start_loc)),
            ')' => Ok(self.make_token(TokenType::RParen, OP_RPAREN, start_loc)),
            '{' => Ok(self.make_token(TokenType::LBrace, OP_LBRACE, start_loc)),
            '}' => Ok(self.make_token(TokenType::RBrace, OP_RBRACE, start_loc)),
            '[' => {
                self.bracket_depth += 1;
                Ok(self.make_token(TokenType::LBracket, OP_LBRACKET, start_loc))
            }
            ']' => {
                self.bracket_depth = self.bracket_depth.saturating_sub(1);
                Ok(self.make_token(TokenType::RBracket, OP_RBRACKET, start_loc))
            }
            '@' => Ok(self.make_token(TokenType::At, "@", start_loc)),
            '?' => Ok(self.make_token(TokenType::Question, "?", start_loc)),
            '|' if self.peek() == Some('|') => {
                self.advance();
                Ok(self.make_token(TokenType::LogicalOr, OP_LOGICAL_OR, start_loc))
            }
            '|' => {
                let token_type = if self.bracket_depth > 0 {
                    TokenType::BarLine
                } else {
                    TokenType::PipeChar
                };
                Ok(self.make_token(token_type, "|", start_loc))
            }
            '&' if self.peek() == Some('&') => {
                self.advance();
                Ok(self.make_token(TokenType::LogicalAnd, OP_LOGICAL_AND, start_loc))
            }
            '&' => Ok(self.make_token(TokenType::Ampersand, "&", start_loc)),
            '^' => Ok(self.make_token(TokenType::Hat, "^", start_loc)),
            '~' if self.peek() == Some('>') => {
                self.advance();
                let mut diag = Diagnostic::new(
                    "RemovedSpelling: '~>' operator is removed per SPEC.md Appendix B; use '->' instead.",
                    start_loc.line,
                    start_loc.column,
                    crate::types::constants::SEVERITY_ERROR,
                )
                .with_code(crate::types::DiagnosticCode::RemovedSpelling);
                diag.suggestion = Some("->".into());
                diag.help = Some("use '->'".into());
                self.diagnostics.push(diag);
                Ok(self.make_token(TokenType::Arrow, OP_ARROW, start_loc))
            }
            '~' => Ok(self.make_token(TokenType::Tilde, "~", start_loc)),
            '#' => {
                let tag = self.scan_hash_tag_or_roman();
                let full = alloc::format!("#{tag}");
                let is_sharp_roman = is_roman_numeral(&full)
                    && (self.bracket_depth > 0 || has_explicit_roman_chord_suffix(&tag));
                let token_type = if is_sharp_roman {
                    TokenType::RomanNum
                } else {
                    TokenType::SymbolTag
                };
                Ok(self.make_token(token_type, &full, start_loc))
            }
            '"' | '\'' => {
                let s = self.scan_string(ch)?;
                Ok(self.make_token(TokenType::String, &s, start_loc))
            }
            '0'..='9' => Ok(self.scan_number(ch, start_loc)),
            c if c.is_alphabetic() || c == '_' => Ok(self.scan_word(c, start_loc)),
            unknown => Err(alloc::format!(
                "Unexpected character '{unknown}' at line {}, col {}",
                start_loc.line,
                start_loc.column
            )),
        }
    }

    fn scan_number(&mut self, initial: char, start_loc: SourceLocation) -> Token {
        let mut text = String::from(initial);

        while let Some(c) = self.peek() {
            if c.is_ascii_digit() || c == '.' {
                if c == '.'
                    && self
                        .peek_ahead(1)
                        .is_some_and(|next| !next.is_ascii_digit())
                {
                    break;
                }
                text.push(self.advance());
            } else if c == '_'
                && self
                    .peek_ahead(1)
                    .is_some_and(|next| next.is_ascii_alphanumeric() || next == '_')
            {
                let suffix = self.scan_identifier_or_tag();
                text.push_str(&suffix);
                break;
            } else {
                break;
            }
        }

        let unit = if let Some(c) = self.peek()
            && c.is_alphabetic()
        {
            Some(self.scan_identifier_or_tag())
        } else {
            None
        };

        match text.parse::<f64>() {
            Ok(num_val) => {
                if let Some(ref u) = unit {
                    let lower_u = u.to_ascii_lowercase();
                    let replacement = match lower_u.as_str() {
                        "sec" | "secs" => Some(alloc::format!("{text}s")),
                        "bt" | "bts" => Some(alloc::format!("{text}beats")),
                        "dotted" => Some(String::from("3/8")),
                        "triplet" => Some(String::from("/8t")),
                        "oct" => Some(alloc::format!("{text}octaves")),
                        "bpm" => Some(text.clone()),
                        _ => None,
                    };
                    if let Some(sug) = replacement {
                        let mut diag = Diagnostic::new(
                            alloc::format!(
                                "RemovedSpelling: unit suffix '{u}' in '{text}{u}' is removed per SPEC.md Appendix B; use '{sug}' instead."
                            ),
                            start_loc.line,
                            start_loc.column,
                            crate::types::constants::SEVERITY_ERROR,
                        )
                        .with_code(crate::types::DiagnosticCode::RemovedSpelling);
                        diag.suggestion = Some(CompactIdent::new(&sug));
                        diag.help = Some(CompactIdent::new(&alloc::format!("use '{sug}'")));
                        self.diagnostics.push(diag);
                    }
                }
                Token {
                    token_type: TokenType::Number,
                    value: CompactIdent::new(&text),
                    num_value: Some(num_val),
                    unit: unit.as_deref().map(CompactIdent::new),
                    start: start_loc,
                    end: self.current_loc(),
                }
            }
            Err(_parse_err) => {
                // Only warn for genuinely malformed numbers (e.g., 1.2.3 with multiple dots)
                // Beat patterns like 2_4 are valid identifiers, not malformed numbers
                if text.contains('.') {
                    self.diagnostics.push(Diagnostic::new(
                        alloc::format!("Malformed number literal '{text}', treating as identifier"),
                        start_loc.line,
                        start_loc.column,
                        crate::types::constants::SEVERITY_WARNING,
                    ));
                }
                Token {
                    token_type: TokenType::Ident,
                    value: CompactIdent::new(&text),
                    num_value: None,
                    unit: None,
                    start: start_loc,
                    end: self.current_loc(),
                }
            }
        }
    }

    fn scan_string(&mut self, quote: char) -> Result<String, String> {
        if self.peek() == Some(quote) && self.peek_ahead(1) == Some(quote) {
            self.advance();
            self.advance();
            return self.scan_triple_quoted_string(quote);
        }
        let mut s = String::new();
        while !self.is_at_end() {
            let c = self.advance();
            if c == quote {
                return Ok(s);
            }
            if c == '\\' && !self.is_at_end() {
                let esc = self.advance();
                match esc {
                    'n' => s.push('\n'),
                    't' => s.push('\t'),
                    'r' => s.push('\r'),
                    _ => s.push(esc),
                }
            } else {
                s.push(c);
            }
        }
        Err("Unterminated string literal".to_string())
    }

    fn scan_triple_quoted_string(&mut self, quote: char) -> Result<String, String> {
        let mut raw = String::new();
        while !self.is_at_end() {
            let c = self.advance();
            if c == quote && self.peek() == Some(quote) && self.peek_ahead(1) == Some(quote) {
                self.advance();
                self.advance();
                return Ok(Self::trim_multiline_indent(&raw));
            }
            if c == '\\' && !self.is_at_end() {
                let esc = self.advance();
                match esc {
                    'n' => raw.push('\n'),
                    't' => raw.push('\t'),
                    'r' => raw.push('\r'),
                    _ => raw.push(esc),
                }
            } else if c != '\r' {
                raw.push(c);
            }
        }
        Err("Unterminated triple-quoted string literal".to_string())
    }

    /// Strips a leading/trailing blank line and common leading indentation from a `"""..."""` string.
    fn trim_multiline_indent(raw: &str) -> String {
        const NO_COMMON_INDENT: usize = 0;
        let mut lines: Vec<&str> = raw.split('\n').collect();
        if lines.first().is_some_and(|l| l.trim().is_empty()) {
            lines.remove(0);
        }
        if lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.pop();
        }
        let min_indent = lines
            .iter()
            .filter(|l| !l.trim().is_empty())
            .map(|l| l.chars().take_while(|&c| c == ' ' || c == '\t').count())
            .min()
            .unwrap_or(NO_COMMON_INDENT);
        lines
            .into_iter()
            .map(|l| {
                if l.trim().is_empty() {
                    ""
                } else {
                    let byte_idx = l
                        .char_indices()
                        .nth(min_indent)
                        .map_or(l.len(), |(idx, _)| idx);
                    l[byte_idx..].trim_end()
                }
            })
            .collect::<Vec<&str>>()
            .join("\n")
    }

    fn scan_word(&mut self, initial: char, start_loc: SourceLocation) -> Token {
        const SIX_NINE_SLASH: char = '/';
        const SIX_NINE_NINE: char = '9';
        let mut word = String::from(initial);

        while let Some(c) = self.peek() {
            if c.is_alphanumeric() || c == '_' || c == '#' || c == '°' {
                word.push(self.advance());
            } else {
                break;
            }
        }

        if self.peek() == Some(SIX_NINE_SLASH)
            && self.peek_ahead(1) == Some(SIX_NINE_NINE)
            && !self
                .peek_ahead(2)
                .is_some_and(|c| c.is_alphanumeric() || c == '_')
            && is_six_nine_chord_prefix(&word)
        {
            word.push(self.advance());
            word.push(self.advance());
        }

        // Glued letter-root slash chord (`C/E`, `Bb/D`, `C4/E`, `Bbadd9/D`, `C6/9/G`) so
        // trailing step locks (`:1bar`, `@0.8`) attach to the full slash chord rather than the bass note.
        if self.peek() == Some(SIX_NINE_SLASH)
            && matches!(word.chars().next(), Some('A'..='G'))
            && (crate::theory::is_chord_symbol(&word)
                || (self.bracket_depth > 0
                    && (crate::theory::is_bare_major_triad_symbol(&word)
                        || (!word.contains(crate::theory::PITCH_BEND_DOWN)
                            && parse_note(&word).is_some()))))
        {
            let mut bass = String::new();
            let mut offset = 1usize;
            while let Some(c) = self.peek_ahead(offset) {
                if c.is_alphanumeric() || c == '#' {
                    bass.push(c);
                    offset += 1;
                } else {
                    break;
                }
            }
            if matches!(bass.chars().next(), Some('A'..='G'))
                && !bass.contains(crate::theory::PITCH_BEND_DOWN)
                && parse_note(&bass).is_some()
            {
                word.push(self.advance());
                for _ in 0..bass.chars().count() {
                    word.push(self.advance());
                }
            }
        }

        let token_type = if let Some(kw_type) = match_keyword(&word) {
            kw_type
        } else {
            let starts_uppercase_note = matches!(word.chars().next(), Some('A'..='G'));
            if starts_uppercase_note
                && !word.contains(crate::theory::PITCH_BEND_DOWN)
                && !crate::theory::is_high_extension_chord_symbol(&word)
                && let Some(note_info) = parse_note(&word)
            {
                return Token {
                    token_type: TokenType::Note,
                    value: CompactIdent::new(&word),
                    num_value: Some(note_info.midi),
                    unit: Some(CompactIdent::new(UNIT_MIDI)),
                    start: start_loc,
                    end: self.current_loc(),
                };
            }

            if is_roman_numeral(&word) {
                TokenType::RomanNum
            } else {
                TokenType::Ident
            }
        };

        self.make_token(token_type, &word, start_loc)
    }

    fn scan_identifier_or_tag(&mut self) -> String {
        let mut res = String::new();
        while let Some(c) = self.peek() {
            if c.is_alphanumeric() || c == '_' {
                res.push(self.advance());
            } else {
                break;
            }
        }
        res
    }

    fn scan_hash_tag_or_roman(&mut self) -> String {
        let mut res = String::new();
        while let Some(c) = self.peek() {
            if c.is_alphanumeric() || c == '_' || c == '#' || c == '°' {
                res.push(self.advance());
            } else {
                break;
            }
        }
        res
    }

    fn skip_whitespace_and_comments(&mut self) {
        while !self.is_at_end() {
            match self.peek() {
                Some(' ' | '\t' | '\r' | '\n') => {
                    self.advance();
                }
                Some('/') if self.peek_ahead(1) == Some('/') => {
                    while !self.is_at_end() && self.peek() != Some('\n') {
                        self.advance();
                    }
                }
                _ => break,
            }
        }
    }

    fn make_token(&self, token_type: TokenType, value: &str, start_loc: SourceLocation) -> Token {
        Token {
            token_type,
            value: CompactIdent::new(value),
            num_value: None,
            unit: None,
            start: start_loc,
            end: self.current_loc(),
        }
    }

    fn advance(&mut self) -> char {
        if self.cursor >= self.chars.len() {
            return '\0';
        }
        let (_, ch) = self.chars[self.cursor];
        self.cursor += 1;
        if ch == '\n' {
            self.line += 1;
            self.column = 1;
        } else {
            self.column += 1;
        }
        ch
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.cursor).map(|&(_, ch)| ch)
    }

    fn peek_ahead(&self, offset: usize) -> Option<char> {
        self.chars.get(self.cursor + offset).map(|&(_, ch)| ch)
    }

    const fn is_at_end(&self) -> bool {
        self.cursor >= self.chars.len()
    }

    fn current_loc(&self) -> SourceLocation {
        let offset = self
            .chars
            .get(self.cursor)
            .map_or(self.source.len(), |&(idx, _)| idx);
        SourceLocation {
            line: self.line,
            column: self.column,
            offset,
        }
    }
}

const fn match_keyword(word: &str) -> Option<TokenType> {
    if word.eq_ignore_ascii_case(KW_BPM) {
        Some(TokenType::Bpm)
    } else if word.eq_ignore_ascii_case(KW_ROOT) {
        Some(TokenType::Root)
    } else if word.eq_ignore_ascii_case(KW_SCALE) {
        Some(TokenType::Scale)
    } else if word.eq_ignore_ascii_case(KW_SYNTH) || word.eq_ignore_ascii_case("syn") {
        Some(TokenType::Synth)
    } else if word.eq_ignore_ascii_case(KW_FILTER) || word.eq_ignore_ascii_case("filt") {
        Some(TokenType::Filter)
    } else if word.eq_ignore_ascii_case(KW_EFFECT)
        || word.eq_ignore_ascii_case("fx")
        || word.eq_ignore_ascii_case("eff")
    {
        Some(TokenType::Effect)
    } else if word.eq_ignore_ascii_case(KW_SAMPLE) || word.eq_ignore_ascii_case("smp") {
        Some(TokenType::Sample)
    } else if word.eq_ignore_ascii_case(KW_SECTION)
        || word.eq_ignore_ascii_case("sec")
        || word.eq_ignore_ascii_case("sect")
        || word.eq_ignore_ascii_case("part")
        || word.eq_ignore_ascii_case("scene")
    {
        Some(TokenType::Section)
    } else if word.eq_ignore_ascii_case(KW_SEQ) {
        Some(TokenType::Seq)
    } else if word.eq_ignore_ascii_case(KW_MOD) {
        Some(TokenType::Mod)
    } else if word.eq_ignore_ascii_case(KW_FN) {
        Some(TokenType::Fn)
    } else if word.eq_ignore_ascii_case(KW_RETURN) {
        Some(TokenType::Return)
    } else if word.eq_ignore_ascii_case(KW_LET) {
        Some(TokenType::Let)
    } else if word.eq_ignore_ascii_case(KW_CONST) {
        Some(TokenType::Const)
    } else if word.eq_ignore_ascii_case(KW_LOOP) {
        Some(TokenType::Loop)
    } else if word.eq_ignore_ascii_case(KW_EVERY) {
        Some(TokenType::Every)
    } else if word.eq_ignore_ascii_case(KW_MODULE) {
        Some(TokenType::Module)
    } else if word.eq_ignore_ascii_case(KW_USE) || word.eq_ignore_ascii_case(KW_IMPORT) {
        Some(TokenType::Use)
    } else if word.eq_ignore_ascii_case(KW_ALIAS) {
        Some(TokenType::Alias)
    } else if word.eq_ignore_ascii_case(KW_FROM) {
        Some(TokenType::From)
    } else if word.eq_ignore_ascii_case(KW_AS) {
        Some(TokenType::As)
    } else if word.eq_ignore_ascii_case(KW_SAMPLE_PACK) {
        Some(TokenType::SamplePack)
    } else if word.eq_ignore_ascii_case(KW_PLUGIN) {
        Some(TokenType::Plugin)
    } else if word.eq_ignore_ascii_case(KW_TEST) {
        Some(TokenType::Test)
    } else if word.eq_ignore_ascii_case(KW_ASSERT) {
        Some(TokenType::Assert)
    } else {
        None
    }
}

fn is_six_nine_chord_prefix(word: &str) -> bool {
    const SIX_SUFFIXES: &[&str] = &[
        crate::theory::CHORD_6,
        crate::theory::CHORD_M6,
        crate::theory::CHORD_MIN6,
        crate::theory::CHORD_MAJ6,
    ];
    let mut chars = word.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !('A'..='G').contains(&first) {
        return false;
    }
    let mut rest = chars.as_str();
    while let Some(stripped) = rest
        .strip_prefix(crate::theory::ACCIDENTAL_SHARP)
        .or_else(|| rest.strip_prefix(crate::theory::ACCIDENTAL_FLAT))
    {
        rest = stripped;
    }
    let lower = rest.to_ascii_lowercase();
    if SIX_SUFFIXES.contains(&lower.as_str()) {
        return true;
    }
    let mut lower_chars = lower.chars();
    if let Some(oct_ch) = lower_chars.next()
        && oct_ch.is_ascii_digit()
    {
        let tail = lower_chars.as_str();
        return matches!(
            tail,
            crate::theory::CHORD_M6 | crate::theory::CHORD_MIN6 | crate::theory::CHORD_MAJ6
        );
    }
    false
}

fn is_roman_numeral(s: &str) -> bool {
    crate::theory::is_roman_numeral_symbol(s)
}

#[must_use]
fn has_explicit_roman_chord_suffix(tag: &str) -> bool {
    const EXPLICIT_CHORD_MARKERS: [&str; 9] =
        ["°", "ø", "Ø", "dim", "maj", "min", "sus", "aug", "add"];
    let lower = tag.to_ascii_lowercase();
    tag.chars().any(|c| c.is_ascii_digit())
        || EXPLICIT_CHORD_MARKERS
            .iter()
            .any(|marker| tag.contains(marker) || lower.contains(marker))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_lex_module_and_use_keywords() {
        let input = "module use alias from as sample_pack";
        let mut lexer = Lexer::new(input);
        let tokens = lexer.tokenize().expect("Tokenize failed");

        assert_eq!(tokens.len(), 7); // 6 tokens + EOF
        assert_eq!(tokens[0].token_type, TokenType::Module);
        assert_eq!(tokens[0].value, "module");
        assert_eq!(tokens[1].token_type, TokenType::Use);
        assert_eq!(tokens[1].value, "use");
        assert_eq!(tokens[2].token_type, TokenType::Alias);
        assert_eq!(tokens[2].value, "alias");
        assert_eq!(tokens[3].token_type, TokenType::From);
        assert_eq!(tokens[3].value, "from");
        assert_eq!(tokens[4].token_type, TokenType::As);
        assert_eq!(tokens[4].value, "as");
        assert_eq!(tokens[5].token_type, TokenType::SamplePack);
        assert_eq!(tokens[5].value, "sample_pack");
        assert_eq!(tokens[6].token_type, TokenType::Eof);
    }

    #[test]
    fn test_lex_case_insensitive_keywords() {
        let input = "MODULE Use ALIAS FROM As SAMPLE_PACK";
        let mut lexer = Lexer::new(input);
        let tokens = lexer.tokenize().expect("Tokenize failed");

        assert_eq!(tokens[0].token_type, TokenType::Module);
        assert_eq!(tokens[1].token_type, TokenType::Use);
        assert_eq!(tokens[2].token_type, TokenType::Alias);
        assert_eq!(tokens[3].token_type, TokenType::From);
        assert_eq!(tokens[4].token_type, TokenType::As);
        assert_eq!(tokens[5].token_type, TokenType::SamplePack);
    }

    #[test]
    fn test_lex_import_statements() {
        let input = r#"
            use Drums as D
            use { kick, snare as s } from "drums.tona"
            use sample_pack "trap", from: "https://packs.io/trap.zip"
            alias #lofi = #chillhop = #boombap
        "#;
        let mut lexer = Lexer::new(input);
        let tokens = lexer.tokenize().expect("Tokenize failed");
        assert_eq!(lexer.diagnostics.len(), 0);
        assert_ne!(tokens.len(), 0);
    }

    #[test]
    fn test_lex_test_and_assert_keywords() {
        let input = "test assert";
        let mut lexer = Lexer::new(input);
        let tokens = lexer.tokenize().expect("Tokenize failed");

        assert_eq!(tokens.len(), 3); // 2 tokens + EOF
        assert_eq!(tokens[0].token_type, TokenType::Test);
        assert_eq!(tokens[0].value, "test");
        assert_eq!(tokens[0].start.line, 1);
        assert_eq!(tokens[0].start.column, 1);

        assert_eq!(tokens[1].token_type, TokenType::Assert);
        assert_eq!(tokens[1].value, "assert");
        assert_eq!(tokens[1].start.line, 1);
        assert_eq!(tokens[1].start.column, 6);

        assert_eq!(tokens[2].token_type, TokenType::Eof);
    }

    #[test]
    fn test_lex_case_insensitive_test_and_assert() {
        let input = "TEST Test tEsT ASSERT Assert aSSert";
        let mut lexer = Lexer::new(input);
        let tokens = lexer.tokenize().expect("Tokenize failed");

        assert_eq!(tokens.len(), 7); // 6 tokens + EOF
        assert_eq!(tokens[0].token_type, TokenType::Test);
        assert_eq!(tokens[1].token_type, TokenType::Test);
        assert_eq!(tokens[2].token_type, TokenType::Test);
        assert_eq!(tokens[3].token_type, TokenType::Assert);
        assert_eq!(tokens[4].token_type, TokenType::Assert);
        assert_eq!(tokens[5].token_type, TokenType::Assert);
    }

    #[test]
    fn test_lex_note_collision_disambiguation() {
        let input = "A4 B3 C#4 assert Assert A";
        let mut lexer = Lexer::new(input);
        let tokens = lexer.tokenize().expect("Tokenize failed");

        assert_eq!(tokens[0].token_type, TokenType::Note);
        assert_eq!(tokens[0].value, "A4");
        assert_eq!(tokens[1].token_type, TokenType::Note);
        assert_eq!(tokens[1].value, "B3");
        assert_eq!(tokens[2].token_type, TokenType::Note);
        assert_eq!(tokens[2].value, "C#4");

        assert_eq!(tokens[3].token_type, TokenType::Assert);
        assert_eq!(tokens[3].value, "assert");
        assert_eq!(tokens[4].token_type, TokenType::Assert);
        assert_eq!(tokens[4].value, "Assert");

        assert_eq!(tokens[5].token_type, TokenType::Note);
        assert_eq!(tokens[5].value, "A");
    }

    #[test]
    fn test_lex_binding_identifier_tokens() {
        let input = r#"let test = 1;
let assert = 2;"#;
        let mut lexer = Lexer::new(input);
        let tokens = lexer.tokenize().expect("Tokenize failed");

        assert_eq!(tokens[0].token_type, TokenType::Let);
        assert_eq!(tokens[1].token_type, TokenType::Test);
        assert_eq!(tokens[1].value, "test");
        assert_eq!(tokens[2].token_type, TokenType::Assign);
        assert_eq!(tokens[3].token_type, TokenType::Number);
        assert_eq!(tokens[4].token_type, TokenType::Semicolon);

        assert_eq!(tokens[5].token_type, TokenType::Let);
        assert_eq!(tokens[6].token_type, TokenType::Assert);
        assert_eq!(tokens[6].value, "assert");
        assert_eq!(tokens[7].token_type, TokenType::Assign);
        assert_eq!(tokens[8].token_type, TokenType::Number);
        assert_eq!(tokens[9].token_type, TokenType::Semicolon);
    }
}
