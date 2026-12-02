//! Span-exact argument editing on device calls (SPEC §8.2, §18, §19 "Turn a knob").
//!
//! A track's devices are addressed by slot: slot `0` is the constructor of the track binding
//! (`Drum(#kick, punch: 0.85)`, or a legacy `Drum { punch: 0.85 }` config block) and slot `n`
//! is the `n`-th chained device (`.lpf(1.2.khz, res: 0.4)`). [`set_device_arg`] updates an
//! argument in place when present — named, or positional per the registry's positional order —
//! and otherwise inserts a canonical `name: value`; [`reset_device_arg`] removes it.
//!
//! Every edit is located with lexer token spans, then validated: the new source must compile
//! with zero errors and, when the input was canonical, `format_script(new) == new`.

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};
use core::fmt;

use audio_engine::{graph::LeadingArgument, modules::registry::eq_ident_normalized};

use super::{
    SurgicalEditResult, apply_surgical_replacement,
    devices::extract_track_device_chain_with_tokens,
    mix::UNIT_DB,
    module_params::{ModuleParamKind, ParamValueUnit, find_module_param},
};
use crate::{
    audio_engine_bridge::{module_registry, resolve_canonical_module},
    formatter::format_script,
    lexer::Lexer,
    types::{Token, TokenType, constants::SEVERITY_ERROR},
};

/// Hertz suffix.
const UNIT_HZ: &str = "hz";
/// Kilohertz suffix (SPEC §18: used from 1000 Hz up).
const UNIT_KHZ: &str = "khz";
/// Millisecond suffix.
const UNIT_MS: &str = "ms";
/// Second suffix (SPEC §18: used from 1 second up).
const UNIT_S: &str = "s";
/// Plural semitone suffix.
const UNIT_SEMITONES: &str = "semitones";
/// Singular semitone suffix (SPEC §18: singular unit for 1).
const UNIT_SEMITONE: &str = "semitone";
/// Factor between a unit and its kilo/milli spelling.
const KILO: f64 = 1000.0;
/// Decimal places kept when writing a number; trailing zeros are then removed (SPEC §18).
const CANONICAL_DECIMALS: usize = 4;
/// Boolean literal spellings.
const LITERAL_TRUE: &str = "true";
/// Boolean literal spellings.
const LITERAL_FALSE: &str = "false";
/// Separator between a named argument's key and value (SPEC §18).
const NAMED_ARG_SEPARATOR: &str = ": ";
/// Separator between call arguments on one line (SPEC §18).
const ARG_SEPARATOR: &str = ", ";

/// A value written into a device argument.
#[derive(Debug, Clone, PartialEq)]
pub enum ArgValue {
    /// Number in `unit`, written in the canonical spelling of that unit (`220.ms`, `1.2.khz`).
    Number {
        /// Value expressed in `unit`.
        value: f64,
        /// Unit of `value`.
        unit: ParamValueUnit,
    },
    /// Symbol tag, with or without the leading `#` (`ladder` → `#ladder`).
    Tag(String),
    /// Boolean literal.
    Bool(bool),
    /// File path written as a string literal.
    Path(String),
}

/// Why a device argument edit was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum DeviceArgError {
    /// The source could not be tokenized.
    Lex(String),
    /// The track binding was not found.
    TrackNotFound(String),
    /// The track has no device in this slot.
    SlotOutOfRange {
        /// Requested slot.
        slot: usize,
        /// Number of slots on the track (constructor included).
        slots: usize,
    },
    /// The call in this slot has no `(...)` or `{...}` argument list.
    NoArgumentList {
        /// Requested slot.
        slot: usize,
    },
    /// The parameter name is not an identifier.
    InvalidParamName(String),
    /// The value cannot be written as `Tona`.
    InvalidValue(String),
    /// Reset of an argument that is not written in the call.
    ArgumentAbsent {
        /// Parameter name.
        param: String,
    },
    /// Removing this positional argument would rebind the positional arguments after it.
    PositionalShift {
        /// Parameter name.
        param: String,
    },
    /// The edited source does not compile cleanly.
    CompileError {
        /// First error message.
        message: String,
        /// 1-based line of the first error.
        line: usize,
    },
    /// The edited source is not in canonical form although the input was.
    NotCanonical,
    /// The computed edit span is invalid.
    InvalidSpan(String),
}

impl fmt::Display for DeviceArgError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Lex(err) => write!(f, "source does not tokenize: {err}"),
            Self::TrackNotFound(err) | Self::InvalidSpan(err) => f.write_str(err),
            Self::SlotOutOfRange { slot, slots } => {
                write!(f, "device slot {slot} does not exist ({slots} slots)")
            }
            Self::NoArgumentList { slot } => {
                write!(f, "device slot {slot} has no argument list")
            }
            Self::InvalidParamName(name) => write!(f, "'{name}' is not a parameter name"),
            Self::InvalidValue(reason) => write!(f, "invalid argument value: {reason}"),
            Self::ArgumentAbsent { param } => write!(f, "argument '{param}' is not written"),
            Self::PositionalShift { param } => write!(
                f,
                "removing positional argument '{param}' would rebind the arguments after it"
            ),
            Self::CompileError { message, line } => {
                write!(f, "edit does not compile (line {line}): {message}")
            }
            Self::NotCanonical => f.write_str("edit breaks canonical formatting"),
        }
    }
}

/// One call on a track that carries device arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceCall {
    /// Slot index (`0` = constructor).
    pub slot: usize,
    /// Callee as written (`Drum`, `lpf`).
    pub callee: String,
    /// Canonical registry module the callee resolves to (`DrumMachine`, `LowPass`).
    pub canonical_module: String,
}

/// Delimiter of a call's argument list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArgDelimiter {
    /// `callee(...)`.
    Paren,
    /// Legacy config block `Callee { ... }`.
    Brace,
}

/// Shape of a written value, used to decide whether a positional argument binds a parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ValueShape {
    Number,
    Tag,
    Bool,
    Path,
}

/// One argument of a call, as a token range.
#[derive(Debug, Clone)]
struct CallArg {
    name: Option<String>,
    first_tok: usize,
    value_tok: usize,
    end_tok: usize,
}

/// A located call with its argument list.
struct ParsedCall<'t> {
    tokens: &'t [Token],
    callee: String,
    canonical: String,
    delimiter: ArgDelimiter,
    open_tok: usize,
    close_tok: usize,
    uses_commas: bool,
    args: Vec<CallArg>,
    leading_args: usize,
}

/// A byte-range replacement.
struct Edit {
    start: usize,
    end: usize,
    replacement: String,
}

/// Lists the constructor and chained device calls of `track` with their canonical modules.
///
/// # Errors
/// [`DeviceArgError::Lex`] or [`DeviceArgError::TrackNotFound`].
pub fn list_device_calls(source: &str, track: &str) -> Result<Vec<DeviceCall>, DeviceArgError> {
    let tokens = tokenize(source)?;
    let starts = call_start_offsets(source, &tokens, track)?;
    let mut calls = Vec::with_capacity(starts.len());
    for (slot, start_byte) in starts.into_iter().enumerate() {
        let callee_tok = callee_token_index(&tokens, start_byte, slot)?;
        let callee = tokens[callee_tok].value.to_string();
        calls.push(DeviceCall {
            slot,
            canonical_module: resolve_canonical_module(&callee),
            callee,
        });
    }
    Ok(calls)
}

/// Sets `param_name` on the call in `slot` of `track` to `value`: updates the argument when it
/// is written (by name, alias or positionally), otherwise inserts `param_name: value`.
///
/// # Errors
/// Any [`DeviceArgError`]; the source is never returned in a non-compiling or (for canonical
/// input) non-canonical state.
pub fn set_device_arg(
    source: &str,
    track: &str,
    slot: usize,
    param_name: &str,
    value: &ArgValue,
) -> Result<SurgicalEditResult, DeviceArgError> {
    validate_param_name(param_name)?;
    let value_text = format_arg_value(value)?;
    let tokens = tokenize(source)?;
    let call = parse_call(source, &tokens, track, slot)?;
    let edit = match find_written_arg(&call, param_name, shape_of_value(value)) {
        Some(index) => replace_value_edit(&call, &call.args[index], value_text),
        None => insertion_edit(
            &call,
            format!("{param_name}{NAMED_ARG_SEPARATOR}{value_text}"),
        ),
    };
    commit(source, edit)
}

/// Removes the argument that sets `param_name` from the call in `slot` of `track`.
///
/// # Errors
/// [`DeviceArgError::ArgumentAbsent`] when nothing sets the parameter,
/// [`DeviceArgError::PositionalShift`] when a later positional argument would be rebound, and
/// the validation errors of [`set_device_arg`].
pub fn reset_device_arg(
    source: &str,
    track: &str,
    slot: usize,
    param_name: &str,
) -> Result<SurgicalEditResult, DeviceArgError> {
    validate_param_name(param_name)?;
    let tokens = tokenize(source)?;
    let call = parse_call(source, &tokens, track, slot)?;
    let shape = shape_of_schema_param(&call.canonical, param_name);
    let index = find_written_arg(&call, param_name, shape).ok_or_else(|| {
        DeviceArgError::ArgumentAbsent {
            param: param_name.to_string(),
        }
    })?;
    let is_positional = call.args[index].name.is_none();
    let later_positional = call.args[index + 1..].iter().any(|arg| arg.name.is_none());
    if is_positional && later_positional {
        return Err(DeviceArgError::PositionalShift {
            param: param_name.to_string(),
        });
    }
    commit(source, removal_edit(&call, index))
}

fn tokenize(source: &str) -> Result<Vec<Token>, DeviceArgError> {
    Lexer::new(source).tokenize().map_err(DeviceArgError::Lex)
}

/// Start byte of every call on `track`: the constructor, then each chained device.
fn call_start_offsets(
    source: &str,
    tokens: &[Token],
    track: &str,
) -> Result<Vec<usize>, DeviceArgError> {
    let chain = extract_track_device_chain_with_tokens(source, tokens, track)
        .map_err(DeviceArgError::TrackNotFound)?;
    Ok(core::iter::once(chain.base_span.start_byte)
        .chain(chain.devices.iter().map(|device| device.span.start_byte))
        .collect())
}

/// Token index of the callee of the call starting at `start_byte` (the constructor token in
/// slot 0, the identifier after the `.` of a chained device).
fn callee_token_index(
    tokens: &[Token],
    start_byte: usize,
    slot: usize,
) -> Result<usize, DeviceArgError> {
    let start_tok = tokens
        .iter()
        .position(|token| token.start.offset == start_byte)
        .ok_or_else(|| {
            DeviceArgError::InvalidSpan(format!("no token starts at byte {start_byte}"))
        })?;
    let callee_tok = if tokens[start_tok].token_type == TokenType::Dot {
        start_tok + 1
    } else {
        start_tok
    };
    if callee_tok < tokens.len() {
        Ok(callee_tok)
    } else {
        Err(DeviceArgError::NoArgumentList { slot })
    }
}

fn parse_call<'t>(
    source: &str,
    tokens: &'t [Token],
    track: &str,
    slot: usize,
) -> Result<ParsedCall<'t>, DeviceArgError> {
    let starts = call_start_offsets(source, tokens, track)?;
    let start_byte = *starts.get(slot).ok_or(DeviceArgError::SlotOutOfRange {
        slot,
        slots: starts.len(),
    })?;
    let callee_tok = callee_token_index(tokens, start_byte, slot)?;
    let open_tok = callee_tok + 1;
    let (delimiter, close_type) = match tokens.get(open_tok).map(|token| &token.token_type) {
        Some(TokenType::LParen) => (ArgDelimiter::Paren, TokenType::RParen),
        Some(TokenType::LBrace) => (ArgDelimiter::Brace, TokenType::RBrace),
        _ => return Err(DeviceArgError::NoArgumentList { slot }),
    };
    let close_tok = matching_close(tokens, open_tok, &close_type)
        .ok_or(DeviceArgError::NoArgumentList { slot })?;
    let callee = tokens[callee_tok].value.to_string();
    let canonical = resolve_canonical_module(&callee);
    let (args, uses_commas) = split_args(tokens, open_tok, close_tok, delimiter);
    let leading_args = if slot == 0 {
        leading_argument_count(&canonical)
    } else {
        0
    };
    Ok(ParsedCall {
        tokens,
        callee,
        canonical,
        delimiter,
        open_tok,
        close_tok,
        uses_commas,
        args,
        leading_args,
    })
}

/// Number of leading positional constructor arguments that do not bind a parameter
/// (SPEC §8.2, from the engine's `LeadingArgument`).
fn leading_argument_count(canonical: &str) -> usize {
    if matches!(
        canonical.to_ascii_lowercase().as_str(),
        "clap"
            | "sandboxedvst3"
            | "clapplugin"
            | "clap_plugin"
            | "vst3plugin"
            | "vst3_plugin"
            | "vst3"
            | "vst"
            | "plugin"
            | "externalplugin"
            | "external_plugin"
    ) {
        return 1;
    }
    match module_registry().get_leading_argument(canonical) {
        LeadingArgument::None => 0,
        LeadingArgument::Variant | LeadingArgument::Source => 1,
        LeadingArgument::Members => usize::MAX,
    }
}

fn matching_close(tokens: &[Token], open_tok: usize, close_type: &TokenType) -> Option<usize> {
    let open_type = &tokens.get(open_tok)?.token_type;
    let mut depth = 0usize;
    for (idx, token) in tokens.iter().enumerate().skip(open_tok) {
        if token.token_type == *open_type {
            depth += 1;
        } else if token.token_type == *close_type {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(idx);
            }
        } else if token.token_type == TokenType::Eof {
            return None;
        }
    }
    None
}

const fn is_opening(token_type: &TokenType) -> bool {
    matches!(
        token_type,
        TokenType::LParen | TokenType::LBracket | TokenType::LBrace
    )
}

const fn is_closing(token_type: &TokenType) -> bool {
    matches!(
        token_type,
        TokenType::RParen | TokenType::RBracket | TokenType::RBrace
    )
}

/// Whether `token` can be the key of a `key: value` argument.
fn is_name_token(token: &Token) -> bool {
    if matches!(
        token.token_type,
        TokenType::Number | TokenType::String | TokenType::SymbolTag
    ) {
        return false;
    }
    is_identifier(&token.value)
}

fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Whether a `key:` entry starts at `idx` on a new line of a legacy config block, whose entries
/// may be separated by newlines instead of commas.
fn starts_braced_entry(tokens: &[Token], idx: usize, arg_start: usize) -> bool {
    idx > arg_start + 2
        && is_name_token(&tokens[idx])
        && tokens
            .get(idx + 1)
            .is_some_and(|next| next.token_type == TokenType::Colon)
        && tokens[idx].start.line > tokens[idx - 1].end.line
}

/// Splits the tokens between `open_tok` and `close_tok` into arguments; also reports whether
/// top-level commas separate them.
fn split_args(
    tokens: &[Token],
    open_tok: usize,
    close_tok: usize,
    delimiter: ArgDelimiter,
) -> (Vec<CallArg>, bool) {
    let mut args = Vec::new();
    let mut depth = 0usize;
    let mut arg_start = open_tok + 1;
    let mut uses_commas = false;
    for idx in open_tok + 1..close_tok {
        let token_type = &tokens[idx].token_type;
        if depth == 0
            && delimiter == ArgDelimiter::Brace
            && starts_braced_entry(tokens, idx, arg_start)
        {
            push_arg(tokens, arg_start, idx, &mut args);
            arg_start = idx;
        }
        if is_opening(token_type) {
            depth += 1;
        } else if is_closing(token_type) {
            depth = depth.saturating_sub(1);
        } else if depth == 0 && matches!(token_type, TokenType::Comma | TokenType::Semicolon) {
            uses_commas |= *token_type == TokenType::Comma;
            push_arg(tokens, arg_start, idx, &mut args);
            arg_start = idx + 1;
        }
    }
    push_arg(tokens, arg_start, close_tok, &mut args);
    (args, uses_commas)
}

fn push_arg(tokens: &[Token], start: usize, end: usize, args: &mut Vec<CallArg>) {
    if start >= end {
        return;
    }
    let named = end - start >= 3
        && is_name_token(&tokens[start])
        && tokens[start + 1].token_type == TokenType::Colon;
    args.push(CallArg {
        name: named.then(|| tokens[start].value.to_string()),
        first_tok: start,
        value_tok: if named { start + 2 } else { start },
        end_tok: end,
    });
}

const fn shape_of_value(value: &ArgValue) -> ValueShape {
    match value {
        ArgValue::Number { .. } => ValueShape::Number,
        ArgValue::Tag(_) => ValueShape::Tag,
        ArgValue::Bool(_) => ValueShape::Bool,
        ArgValue::Path(_) => ValueShape::Path,
    }
}

/// Shape of the values `param_name` takes on `canonical`; a parameter the registry does not
/// describe is treated as numeric.
fn shape_of_schema_param(canonical: &str, param_name: &str) -> ValueShape {
    match find_module_param(canonical, param_name) {
        Ok(Some(param)) => match param.kind {
            ModuleParamKind::Number(_) => ValueShape::Number,
            ModuleParamKind::Enum { .. } => ValueShape::Tag,
            ModuleParamKind::Bool { .. } => ValueShape::Bool,
            ModuleParamKind::Path { .. } => ValueShape::Path,
        },
        Ok(None) => ValueShape::Number,
        Err(err) => {
            tracing::debug!(error = %err, "parameter shape unavailable; assuming a number");
            ValueShape::Number
        }
    }
}

/// Shape of the value written in a positional argument, or `None` for an expression.
fn shape_of_written(tokens: &[Token], arg: &CallArg) -> Option<ValueShape> {
    let first = &tokens[arg.value_tok];
    match first.token_type {
        TokenType::Number | TokenType::Note => Some(ValueShape::Number),
        TokenType::Minus | TokenType::Plus => tokens
            .get(arg.value_tok + 1)
            .filter(|next| next.token_type == TokenType::Number)
            .map(|_| ValueShape::Number),
        TokenType::SymbolTag => Some(ValueShape::Tag),
        TokenType::String => Some(ValueShape::Path),
        TokenType::Ident
            if first.value.as_str() == LITERAL_TRUE || first.value.as_str() == LITERAL_FALSE =>
        {
            Some(ValueShape::Bool)
        }
        _ => None,
    }
}

/// Whether the written argument key `written` addresses parameter `param` on `canonical`.
fn names_match(canonical: &str, written: &str, param: &str) -> bool {
    if eq_ident_normalized(written, param) {
        return true;
    }
    if let (Ok(Some(w_schema)), Ok(Some(p_schema))) = (
        find_module_param(canonical, written),
        find_module_param(canonical, param),
    ) && eq_ident_normalized(&w_schema.name, &p_schema.name)
    {
        return true;
    }
    let registry = module_registry();
    eq_ident_normalized(
        &registry.resolve_parameter_name(canonical, written),
        &registry.resolve_parameter_name(canonical, param),
    )
}

/// Index of the argument that sets `param_name`, by name first, then by positional binding
/// (SPEC §8.2) when the written value has the parameter's shape.
fn find_written_arg(call: &ParsedCall<'_>, param_name: &str, shape: ValueShape) -> Option<usize> {
    let named = call.args.iter().position(|arg| {
        arg.name
            .as_deref()
            .is_some_and(|written| names_match(&call.canonical, written, param_name))
    });
    if named.is_some() {
        return named;
    }
    let order = module_registry().get_call_positional_parameters(&call.canonical, &call.callee);
    call.args
        .iter()
        .enumerate()
        .filter(|(_, arg)| arg.name.is_none())
        .enumerate()
        .find_map(|(positional_index, (arg_index, arg))| {
            let bound = positional_index
                .checked_sub(call.leading_args)
                .and_then(|order_index| order.get(order_index))?;
            let binds = names_match(&call.canonical, bound, param_name)
                && shape_of_written(call.tokens, arg) == Some(shape);
            binds.then_some(arg_index)
        })
}

const fn arg_start_byte(call: &ParsedCall<'_>, arg: &CallArg) -> usize {
    call.tokens[arg.first_tok].start.offset
}

const fn arg_end_byte(call: &ParsedCall<'_>, arg: &CallArg) -> usize {
    call.tokens[arg.end_tok - 1].end.offset
}

const fn replace_value_edit(call: &ParsedCall<'_>, arg: &CallArg, value_text: String) -> Edit {
    Edit {
        start: call.tokens[arg.value_tok].start.offset,
        end: arg_end_byte(call, arg),
        replacement: value_text,
    }
}

const fn inner_span(call: &ParsedCall<'_>) -> (usize, usize) {
    (
        call.tokens[call.open_tok].end.offset,
        call.tokens[call.close_tok].start.offset,
    )
}

fn insertion_edit(call: &ParsedCall<'_>, arg_text: String) -> Edit {
    let Some(last) = call.args.last() else {
        let (start, end) = inner_span(call);
        let replacement = match call.delimiter {
            ArgDelimiter::Paren => arg_text,
            ArgDelimiter::Brace => format!(" {arg_text} "),
        };
        return Edit {
            start,
            end,
            replacement,
        };
    };
    let last_start = &call.tokens[last.first_tok].start;
    let is_multiline = last_start.line != call.tokens[call.open_tok].start.line;
    let trailing_comma_tok = call
        .tokens
        .get(last.end_tok)
        .filter(|tok| last.end_tok < call.close_tok && tok.token_type == TokenType::Comma);

    if is_multiline {
        let indent = " ".repeat(last_start.column.saturating_sub(1));
        if let Some(comma_tok) = trailing_comma_tok {
            let at = comma_tok.end.offset;
            return Edit {
                start: at,
                end: at,
                replacement: format!("\n{indent}{arg_text},"),
            };
        }
        let at = arg_end_byte(call, last);
        let comma = if call.delimiter == ArgDelimiter::Paren || call.uses_commas {
            ","
        } else {
            ""
        };
        return Edit {
            start: at,
            end: at,
            replacement: format!("{comma}\n{indent}{arg_text}{comma}"),
        };
    }

    let at = arg_end_byte(call, last);
    let end = trailing_comma_tok.map_or(at, |tok| tok.end.offset);
    Edit {
        start: at,
        end,
        replacement: format!("{ARG_SEPARATOR}{arg_text}"),
    }
}

fn removal_edit(call: &ParsedCall<'_>, index: usize) -> Edit {
    let (start, end) = if call.args.len() == 1 {
        inner_span(call)
    } else if let Some(next) = call.args.get(index + 1) {
        (
            arg_start_byte(call, &call.args[index]),
            arg_start_byte(call, next),
        )
    } else {
        let is_multiline = call.tokens[call.args[index].first_tok].start.line
            != call.tokens[call.open_tok].start.line;
        let default_end = arg_end_byte(call, &call.args[index]);
        let end = if !is_multiline
            && call.args[index].end_tok < call.close_tok
            && call.tokens[call.args[index].end_tok].token_type == TokenType::Comma
        {
            call.tokens[call.args[index].end_tok].end.offset
        } else {
            default_end
        };
        (arg_end_byte(call, &call.args[index - 1]), end)
    };
    Edit {
        start,
        end,
        replacement: String::new(),
    }
}

fn minimal_utf8_diff_edit(source: &str, target: &str) -> Edit {
    let src_bytes = source.as_bytes();
    let tgt_bytes = target.as_bytes();
    let mut prefix = 0usize;
    let max_prefix = src_bytes.len().min(tgt_bytes.len());
    while prefix < max_prefix && src_bytes[prefix] == tgt_bytes[prefix] {
        prefix += 1;
    }
    while prefix > 0 && (!source.is_char_boundary(prefix) || !target.is_char_boundary(prefix)) {
        prefix -= 1;
    }

    let mut suffix = 0usize;
    let max_suffix = (src_bytes.len() - prefix).min(tgt_bytes.len() - prefix);
    while suffix < max_suffix
        && src_bytes[src_bytes.len() - 1 - suffix] == tgt_bytes[tgt_bytes.len() - 1 - suffix]
    {
        suffix += 1;
    }
    while suffix > 0
        && (!source.is_char_boundary(src_bytes.len() - suffix)
            || !target.is_char_boundary(tgt_bytes.len() - suffix))
    {
        suffix -= 1;
    }

    Edit {
        start: prefix,
        end: src_bytes.len() - suffix,
        replacement: target[prefix..tgt_bytes.len() - suffix].to_string(),
    }
}

fn commit(source: &str, edit: Edit) -> Result<SurgicalEditResult, DeviceArgError> {
    let result = apply_surgical_replacement(source, edit.start, edit.end, edit.replacement)
        .map_err(DeviceArgError::InvalidSpan)?;
    let prev_errors = if result
        .diagnostics
        .iter()
        .any(|diag| diag.severity.as_str() == SEVERITY_ERROR)
    {
        crate::compile(source)
            .diagnostics
            .iter()
            .filter(|diag| diag.severity.as_str() == SEVERITY_ERROR)
            .count()
    } else {
        0
    };
    let new_errors = result
        .diagnostics
        .iter()
        .filter(|diag| diag.severity.as_str() == SEVERITY_ERROR)
        .count();
    if new_errors > prev_errors
        && let Some(error) = result
            .diagnostics
            .iter()
            .find(|diag| diag.severity.as_str() == SEVERITY_ERROR)
    {
        return Err(DeviceArgError::CompileError {
            message: error.message.to_string(),
            line: error.line,
        });
    }
    if format_script(source) == source {
        let canonical = format_script(&result.new_source);
        if canonical != result.new_source {
            if format_script(&canonical) != canonical {
                return Err(DeviceArgError::NotCanonical);
            }
            let diff = minimal_utf8_diff_edit(source, &canonical);
            let canon_result =
                apply_surgical_replacement(source, diff.start, diff.end, diff.replacement)
                    .map_err(DeviceArgError::InvalidSpan)?;
            let canon_errors = canon_result
                .diagnostics
                .iter()
                .filter(|diag| diag.severity.as_str() == SEVERITY_ERROR)
                .count();
            if canon_errors > prev_errors
                && let Some(error) = canon_result
                    .diagnostics
                    .iter()
                    .find(|diag| diag.severity.as_str() == SEVERITY_ERROR)
            {
                return Err(DeviceArgError::CompileError {
                    message: error.message.to_string(),
                    line: error.line,
                });
            }
            return Ok(canon_result);
        }
    }
    Ok(result)
}

fn validate_param_name(param_name: &str) -> Result<(), DeviceArgError> {
    if is_identifier(param_name) {
        Ok(())
    } else {
        Err(DeviceArgError::InvalidParamName(param_name.to_string()))
    }
}

/// Writes `value` in canonical `Tona` form (SPEC §18).
///
/// # Errors
/// [`DeviceArgError::InvalidValue`] for non-finite numbers, tags that are not identifiers, and
/// paths that cannot be a string literal.
pub fn format_arg_value(value: &ArgValue) -> Result<String, DeviceArgError> {
    match value {
        ArgValue::Number { value, unit } => format_number(*value, *unit),
        ArgValue::Tag(tag) => {
            let bare = tag.trim_start_matches('#');
            let valid =
                !bare.is_empty() && bare.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            if valid {
                Ok(format!("#{bare}"))
            } else {
                Err(DeviceArgError::InvalidValue(format!(
                    "'{tag}' is not a tag"
                )))
            }
        }
        ArgValue::Bool(flag) => Ok(String::from(if *flag {
            LITERAL_TRUE
        } else {
            LITERAL_FALSE
        })),
        ArgValue::Path(path) => {
            let valid = !path.is_empty() && !path.chars().any(|c| matches!(c, '"' | '\\' | '\n'));
            if valid {
                Ok(format!("\"{path}\""))
            } else {
                Err(DeviceArgError::InvalidValue(format!(
                    "'{path}' cannot be written as a path literal"
                )))
            }
        }
    }
}

fn format_number(value: f64, unit: ParamValueUnit) -> Result<String, DeviceArgError> {
    if !value.is_finite() {
        return Err(DeviceArgError::InvalidValue(format!(
            "{value} is not finite"
        )));
    }
    let text = match unit {
        ParamValueUnit::Plain => format_decimal(value),
        ParamValueUnit::Hertz if value.abs() >= KILO => with_unit(value / KILO, UNIT_KHZ),
        ParamValueUnit::Hertz => with_unit(value, UNIT_HZ),
        ParamValueUnit::Milliseconds if value.abs() >= KILO => with_unit(value / KILO, UNIT_S),
        ParamValueUnit::Milliseconds => with_unit(value, UNIT_MS),
        ParamValueUnit::Seconds if value.abs() < 1.0 => with_unit(value * KILO, UNIT_MS),
        ParamValueUnit::Seconds => with_unit(value, UNIT_S),
        ParamValueUnit::Decibels => with_unit(value, UNIT_DB),
        ParamValueUnit::Semitones => {
            let number = format_decimal(value);
            let suffix = if number == "1" {
                UNIT_SEMITONE
            } else {
                UNIT_SEMITONES
            };
            format!("{number}{suffix}")
        }
    };
    Ok(text)
}

fn with_unit(value: f64, suffix: &str) -> String {
    format!("{}{suffix}", format_decimal(value))
}

/// Writes `value` with no trailing zeros and a leading zero (SPEC §18 rule 5).
fn format_decimal(value: f64) -> String {
    let fixed = format!("{value:.CANONICAL_DECIMALS$}");
    let trimmed = fixed.trim_end_matches('0').trim_end_matches('.');
    if trimmed == "-0" {
        String::from("0")
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests;
