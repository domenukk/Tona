//! Shared quote-, triple-quote-, and comment-aware line scanning primitives for the Tona formatter.
//!
//! Single source of truth for scanning `"..."`, `'...'`, `"""..."""`, `'''...'''`, backslash
//! escapes, and `//` line comments across `formatter.rs`, `alignment.rs`, and `canonical_order.rs`.

use alloc::string::String;

/// Delimiter flavor of an open multi-line triple-quoted string literal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TripleQuoteKind {
    /// Triple double-quoted literal (`"""..."""`).
    Double,
    /// Triple single-quoted literal (`'''...'''`).
    Single,
}

impl TripleQuoteKind {
    /// Returns the 3-character opening/closing delimiter slice.
    #[must_use]
    pub const fn delimiter(self) -> &'static str {
        match self {
            Self::Double => "\"\"\"",
            Self::Single => "'''",
        }
    }

    #[must_use]
    pub const fn same_kind(self, other: Self) -> bool {
        matches!(
            (self, other),
            (Self::Double, Self::Double) | (Self::Single, Self::Single)
        )
    }
}

#[must_use]
const fn matches_triple_at(bytes: &[u8], i: usize, expected: TripleQuoteKind) -> bool {
    match triple_quote_at(bytes, i) {
        Some(found) => found.same_kind(expected),
        None => false,
    }
}

#[must_use]
pub const fn is_escaped_quote(bytes: &[u8], quote_idx: usize) -> bool {
    let mut backslashes = 0usize;
    let mut k = quote_idx;
    while k > 0 && bytes[k - 1] == b'\\' {
        backslashes += 1;
        k -= 1;
    }
    backslashes % 2 == 1
}

#[must_use]
pub const fn is_escaped_char_quote(chars: &[char], quote_idx: usize) -> bool {
    let mut backslashes = 0usize;
    let mut k = quote_idx;
    while k > 0 && chars[k - 1] == '\\' {
        backslashes += 1;
        k -= 1;
    }
    backslashes % 2 == 1
}

#[must_use]
pub const fn triple_quote_at(bytes: &[u8], i: usize) -> Option<TripleQuoteKind> {
    if i + 2 >= bytes.len() || is_escaped_quote(bytes, i) {
        return None;
    }
    if bytes[i] == b'"' && bytes[i + 1] == b'"' && bytes[i + 2] == b'"' {
        Some(TripleQuoteKind::Double)
    } else if bytes[i] == b'\'' && bytes[i + 1] == b'\'' && bytes[i + 2] == b'\'' {
        Some(TripleQuoteKind::Single)
    } else {
        None
    }
}

#[must_use]
pub const fn triple_quote_char_at(chars: &[char], i: usize) -> Option<TripleQuoteKind> {
    if i + 2 >= chars.len() || is_escaped_char_quote(chars, i) {
        return None;
    }
    if chars[i] == '"' && chars[i + 1] == '"' && chars[i + 2] == '"' {
        Some(TripleQuoteKind::Double)
    } else if chars[i] == '\'' && chars[i + 1] == '\'' && chars[i + 2] == '\'' {
        Some(TripleQuoteKind::Single)
    } else {
        None
    }
}

/// Finds the first `"""` or `'''` opening outside single-line strings and line comments.
#[must_use]
pub const fn find_triple_quote_outside_single_str(line: &str) -> Option<(usize, TripleQuoteKind)> {
    let bytes = line.as_bytes();
    let mut quote_char: Option<u8> = None;
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(q) = quote_char {
            if bytes[i] == q && !is_escaped_quote(bytes, i) {
                quote_char = None;
            }
            i += 1;
            continue;
        }
        if let Some(tk) = triple_quote_at(bytes, i) {
            return Some((i, tk));
        }
        if matches!(bytes[i], b'"' | b'\'') && !is_escaped_quote(bytes, i) {
            quote_char = Some(bytes[i]);
        } else if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            break;
        }
        i += 1;
    }
    None
}

/// Splits `line` at the first `//` comment outside `"..."`, `'...'`, `"""..."""`, and `'''...'''`.
#[must_use]
pub fn split_code_and_comment(line: &str) -> (&str, &str) {
    let bytes = line.as_bytes();
    let mut quote_char: Option<u8> = None;
    let mut active_triple: Option<TripleQuoteKind> = None;
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(tk) = active_triple {
            if matches_triple_at(bytes, i, tk) {
                active_triple = None;
                i += 3;
                continue;
            }
            i += 1;
            continue;
        }
        if let Some(q) = quote_char {
            if bytes[i] == q && !is_escaped_quote(bytes, i) {
                quote_char = None;
            }
            i += 1;
            continue;
        }
        if let Some(tk) = triple_quote_at(bytes, i) {
            active_triple = Some(tk);
            i += 3;
            continue;
        }
        if matches!(bytes[i], b'"' | b'\'') && !is_escaped_quote(bytes, i) {
            quote_char = Some(bytes[i]);
        } else if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            return (&line[..i], &line[i..]);
        }
        i += 1;
    }
    (line, "")
}

/// Scans `line` starting from `active_triple`, updating `active_triple` across `"""` / `'''`
/// boundaries and returning `(open_braces, close_braces)` occurring outside strings and comments.
#[must_use]
pub const fn scan_line_triple_and_braces(
    line: &str,
    active_triple: &mut Option<TripleQuoteKind>,
) -> (usize, usize) {
    let bytes = line.as_bytes();
    let mut quote_char: Option<u8> = None;
    let mut opens = 0usize;
    let mut closes = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(tk) = *active_triple {
            if matches_triple_at(bytes, i, tk) {
                *active_triple = None;
                i += 3;
                continue;
            }
            i += 1;
            continue;
        }
        if let Some(q) = quote_char {
            if bytes[i] == q && !is_escaped_quote(bytes, i) {
                quote_char = None;
            }
            i += 1;
            continue;
        }
        if let Some(tk) = triple_quote_at(bytes, i) {
            *active_triple = Some(tk);
            i += 3;
            continue;
        }
        let b = bytes[i];
        if matches!(b, b'"' | b'\'') && !is_escaped_quote(bytes, i) {
            quote_char = Some(b);
        } else if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            break;
        } else if b == b'{' {
            opens += 1;
        } else if b == b'}' {
            closes += 1;
        }
        i += 1;
    }
    (opens, closes)
}

#[must_use]
pub const fn count_braces_outside_strings(code: &str) -> (usize, usize) {
    let mut active_triple = None;
    scan_line_triple_and_braces(code, &mut active_triple)
}

#[must_use]
pub fn has_open_brace_outside_strings(lines: &[String]) -> bool {
    let mut active_triple = None;
    for line in lines {
        let (opens, _) = scan_line_triple_and_braces(line, &mut active_triple);
        if opens > 0 {
            return true;
        }
    }
    false
}

/// Counts net open/close delimiters on `code` outside strings/comments, updating `active_triple`.
#[must_use]
pub const fn count_delims_with_triple(
    code: &str,
    active_triple: &mut Option<TripleQuoteKind>,
    include_braces: bool,
) -> isize {
    let bytes = code.as_bytes();
    let mut quote_char: Option<u8> = None;
    let mut net = 0isize;
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(tk) = *active_triple {
            if matches_triple_at(bytes, i, tk) {
                *active_triple = None;
                i += 3;
                continue;
            }
            i += 1;
            continue;
        }
        if let Some(q) = quote_char {
            if bytes[i] == q && !is_escaped_quote(bytes, i) {
                quote_char = None;
            }
            i += 1;
            continue;
        }
        if let Some(tk) = triple_quote_at(bytes, i) {
            *active_triple = Some(tk);
            i += 3;
            continue;
        }
        let b = bytes[i];
        if matches!(b, b'"' | b'\'') && !is_escaped_quote(bytes, i) {
            quote_char = Some(b);
        } else if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            break;
        } else if b == b'[' || b == b'(' || (include_braces && b == b'{') {
            net += 1;
        } else if b == b']' || b == b')' || (include_braces && b == b'}') {
            net -= 1;
        }
        i += 1;
    }
    net
}

/// Returns `true` if `code` contains a `->` arrow at delimiter depth 0 outside strings/comments.
#[must_use]
pub const fn has_top_level_routing_arrow(code: &str) -> bool {
    let bytes = code.as_bytes();
    let mut depth = 0usize;
    let mut quote_char: Option<u8> = None;
    let mut active_triple: Option<TripleQuoteKind> = None;
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(tk) = active_triple {
            if matches_triple_at(bytes, i, tk) {
                active_triple = None;
                i += 3;
                continue;
            }
            i += 1;
            continue;
        }
        if let Some(q) = quote_char {
            if bytes[i] == q && !is_escaped_quote(bytes, i) {
                quote_char = None;
            }
            i += 1;
            continue;
        }
        if let Some(tk) = triple_quote_at(bytes, i) {
            active_triple = Some(tk);
            i += 3;
            continue;
        }
        let b = bytes[i];
        if matches!(b, b'"' | b'\'') && !is_escaped_quote(bytes, i) {
            quote_char = Some(b);
        } else if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            break;
        } else if matches!(b, b'(' | b'[' | b'{') {
            depth += 1;
        } else if matches!(b, b')' | b']' | b'}') {
            depth = depth.saturating_sub(1);
        } else if depth == 0 && i + 1 < bytes.len() && b == b'-' && bytes[i + 1] == b'>' {
            return true;
        }
        i += 1;
    }
    false
}

#[must_use]
pub fn contains_token_outside_strings(code: &str, needle: &str) -> bool {
    let bytes = code.as_bytes();
    let mut quote_char: Option<u8> = None;
    let mut active_triple: Option<TripleQuoteKind> = None;
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(tk) = active_triple {
            if matches_triple_at(bytes, i, tk) {
                active_triple = None;
                i += 3;
                continue;
            }
            i += code[i..].chars().next().map_or(1, char::len_utf8);
            continue;
        }
        if let Some(q) = quote_char {
            if bytes[i] == q && !is_escaped_quote(bytes, i) {
                quote_char = None;
            }
            i += code[i..].chars().next().map_or(1, char::len_utf8);
            continue;
        }
        if let Some(tk) = triple_quote_at(bytes, i) {
            active_triple = Some(tk);
            i += 3;
            continue;
        }
        if matches!(bytes[i], b'"' | b'\'') && !is_escaped_quote(bytes, i) {
            quote_char = Some(bytes[i]);
            i += 1;
            continue;
        }
        if code[i..].starts_with(needle) {
            return true;
        }
        i += code[i..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

#[must_use]
pub const fn ends_inside_string(code: &str) -> bool {
    let bytes = code.as_bytes();
    let mut quote_char: Option<u8> = None;
    let mut active_triple: Option<TripleQuoteKind> = None;
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(tk) = active_triple {
            if matches_triple_at(bytes, i, tk) {
                active_triple = None;
                i += 3;
                continue;
            }
            i += 1;
            continue;
        }
        if let Some(q) = quote_char {
            if bytes[i] == q && !is_escaped_quote(bytes, i) {
                quote_char = None;
            }
            i += 1;
            continue;
        }
        if let Some(tk) = triple_quote_at(bytes, i) {
            active_triple = Some(tk);
            i += 3;
            continue;
        }
        if matches!(bytes[i], b'"' | b'\'') && !is_escaped_quote(bytes, i) {
            quote_char = Some(bytes[i]);
        }
        i += 1;
    }
    quote_char.is_some() || active_triple.is_some()
}

#[must_use]
pub fn remove_literal_outside_strings(code: &str, needle: &str) -> String {
    let bytes = code.as_bytes();
    let mut out = String::with_capacity(code.len());
    let mut quote_char: Option<u8> = None;
    let mut active_triple: Option<TripleQuoteKind> = None;
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(tk) = active_triple {
            if matches_triple_at(bytes, i, tk) {
                out.push_str(tk.delimiter());
                active_triple = None;
                i += 3;
                continue;
            }
            if let Some(ch) = code[i..].chars().next() {
                out.push(ch);
                i += ch.len_utf8();
            } else {
                break;
            }
            continue;
        }
        if let Some(q) = quote_char {
            if bytes[i] == q && !is_escaped_quote(bytes, i) {
                quote_char = None;
            }
            if let Some(ch) = code[i..].chars().next() {
                out.push(ch);
                i += ch.len_utf8();
            } else {
                break;
            }
            continue;
        }
        if let Some(tk) = triple_quote_at(bytes, i) {
            out.push_str(tk.delimiter());
            active_triple = Some(tk);
            i += 3;
            continue;
        }
        if matches!(bytes[i], b'"' | b'\'') && !is_escaped_quote(bytes, i) {
            quote_char = Some(bytes[i]);
            out.push(bytes[i] as char);
            i += 1;
            continue;
        }
        if code[i..].starts_with(needle) {
            i += needle.len();
            continue;
        }
        if let Some(ch) = code[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

#[must_use]
fn is_default_arg_end_boundary(tail: &str) -> bool {
    let rest = tail.trim_start_matches([' ', '\t']);
    rest.is_empty()
        || matches!(rest.as_bytes()[0], b',' | b')' | b'}' | b'\n' | b'\r')
        || rest.starts_with("//")
}

#[must_use]
pub fn strip_default_arg_outside_strings(code: &str, def_arg: &str) -> String {
    const LEADING_COMMA_PREFIX: &str = ", ";
    const OPEN_BRACE_SPACE: &str = "{ ";
    const TRAILING_COMMA_SPACE: &str = ", ";

    let bytes = code.as_bytes();
    let mut out = String::with_capacity(code.len());
    let mut i = 0usize;
    let mut quote_char: Option<u8> = None;
    let mut active_triple: Option<TripleQuoteKind> = None;

    while i < bytes.len() {
        if let Some(tk) = active_triple {
            if matches_triple_at(bytes, i, tk) {
                out.push_str(tk.delimiter());
                active_triple = None;
                i += 3;
                continue;
            }
            if let Some(ch) = code[i..].chars().next() {
                out.push(ch);
                i += ch.len_utf8();
            } else {
                break;
            }
            continue;
        }
        if let Some(q) = quote_char {
            if bytes[i] == q && !is_escaped_quote(bytes, i) {
                quote_char = None;
            }
            if let Some(ch) = code[i..].chars().next() {
                out.push(ch);
                i += ch.len_utf8();
            } else {
                break;
            }
            continue;
        }
        if let Some(tk) = triple_quote_at(bytes, i) {
            out.push_str(tk.delimiter());
            active_triple = Some(tk);
            i += 3;
            continue;
        }
        if matches!(bytes[i], b'"' | b'\'') && !is_escaped_quote(bytes, i) {
            quote_char = Some(bytes[i]);
            out.push(bytes[i] as char);
            i += 1;
            continue;
        }

        let tail = &code[i..];
        if let Some(after_comma) = tail
            .strip_prefix(LEADING_COMMA_PREFIX)
            .and_then(|s| s.strip_prefix(def_arg))
            && is_default_arg_end_boundary(after_comma)
        {
            i += LEADING_COMMA_PREFIX.len() + def_arg.len();
            continue;
        }
        if let Some(after_arg) = tail.strip_prefix('(').and_then(|s| s.strip_prefix(def_arg)) {
            if after_arg.starts_with(TRAILING_COMMA_SPACE) {
                out.push('(');
                i += 1 + def_arg.len() + TRAILING_COMMA_SPACE.len();
                continue;
            }
            let ws_trimmed = after_arg.trim_start_matches([' ', '\t']);
            if ws_trimmed.starts_with(')') {
                out.push_str("()");
                i += 1 + def_arg.len() + (after_arg.len() - ws_trimmed.len()) + 1;
                continue;
            }
        }
        if let Some(after_arg) = tail
            .strip_prefix(OPEN_BRACE_SPACE)
            .and_then(|s| s.strip_prefix(def_arg))
        {
            if after_arg.starts_with(TRAILING_COMMA_SPACE) {
                out.push_str(OPEN_BRACE_SPACE);
                i += OPEN_BRACE_SPACE.len() + def_arg.len() + TRAILING_COMMA_SPACE.len();
                continue;
            }
            let ws_trimmed = after_arg.trim_start_matches([' ', '\t']);
            if ws_trimmed.starts_with('}') {
                out.push_str("{}");
                i += OPEN_BRACE_SPACE.len()
                    + def_arg.len()
                    + (after_arg.len() - ws_trimmed.len())
                    + 1;
                continue;
            }
        }

        if let Some(ch) = code[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }

    out
}
