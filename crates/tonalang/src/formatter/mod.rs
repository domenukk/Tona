//! Canonical `Tona` Code Formatter (`tona-fmt`, SPEC §18).
//!
//! Enforces canonical style:
//! - 4-space indentation inside `{ ... }` blocks (`section`, `mix`, `song`, `live`, `fn`, etc.).
//! - Drops trailing `;` at line ends.
//! - Drops bare terminal `> out` and `> master` hops.
//! - Preserves note-to-note pitch glides (`F#2->A2`, `C3->G3`) without spaces, while spacing
//!   ramp/modulation `->` (`300hz -> 1.8khz`).
//! - Top-level canonical group ordering (settings -> use -> values/presets/macros -> tracks -> routing -> mix -> sections -> song -> live).
//! - One-line calls whenever the statement fits in 100 chars; struct-style multi-line formatting
//!   with trailing commas for calls with `>= 2` arguments that do not fit (or that contain
//!   multi-line nested calls).
//! - Over-wide top-level `a + b + ...` concatenations wrap one operand per line, `+` under `=`.
//! - 2 spaces between beat groups in step patterns (`[X _ _ _  x _ _ _  X _ _ _  x _ x _]`) and
//!   vertical step-column alignment on multi-bar `[ ... | ... ]` patterns.
//! - Pattern rows wider than 100 chars wrap at beat boundaries, further chunks under the first
//!   step.
//! - Column alignment on track assignments and block rows (`mix { }`, `song { }`, `live { }`).
//! - Singular units for 1 (`1bar`, `1beat`, `1semitone`, `1octave`).
//! - Omission of default arguments (`gain: 0db`, `pan: 0`, `from: 0beats`, `#smooth` on ramps).

extern crate alloc;

pub mod alignment;
pub mod bar_align;
pub mod call_layout;
pub mod canonical_order;
pub(crate) mod concat_layout;
pub mod fix;
pub mod pattern;
mod row_join;
mod row_wrap;
pub(crate) mod scan;
pub mod song_alignment;

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

pub(crate) use scan::{
    count_braces_outside_strings, is_escaped_char_quote, is_escaped_quote, split_code_and_comment,
};

use crate::theory::parse_note;

/// Formats a `Tona` source text into its canonical representation (SPEC §18).
#[must_use]
pub fn format_script(input: &str) -> String {
    let out = tona_fmt(input);
    crate::lens::workspace::batched_clip_ops::seed_canonical_prefix_from_formatted_script(&out);
    out
}

/// Primary formatter entry point (`tona-fmt`, SPEC §18).
#[must_use]
pub fn tona_fmt(input: &str) -> String {
    if input.trim().is_empty() {
        return if input.ends_with('\n') {
            "\n".to_string()
        } else {
            String::new()
        };
    }

    // A hand-wrapped pattern block keeps its layout while its lines fit; one that still has a
    // line wider than the limit is joined into one row per bar and laid out again.
    let formatted = format_canonical(input);
    let result = match row_join::join_overwide_hand_wrapped_blocks(&formatted) {
        Some(rejoined) => format_canonical(&rejoined),
        None => formatted,
    };
    crate::lens::workspace::batched_clip_ops::warm_formatted_script_blocks(&result);
    result
}

/// Runs one full formatting pass over the non-empty source text `input`.
fn format_canonical(input: &str) -> String {
    // Step 1: One logical line per wrapped pattern row, top-level canonical group ordering, and
    // logical multi-line call normalization
    let rejoined_rows = row_join::join_formatter_wrapped_rows(input).join("\n");
    let ordered = canonical_order::order_file_canonical(&rejoined_rows);
    let normalized_lines = concat_layout::join_concat_continuations(
        call_layout::join_multiline_calls_for_reformat(&ordered),
    );
    let ordered_lines: Vec<&str> = normalized_lines.iter().map(String::as_str).collect();

    // Step 2: Line-by-line normalization, struct-style call layout, and block indentation
    let mut formatted_lines = Vec::new();
    let mut state = FormatLoopState::new();

    for (line_idx, &line) in ordered_lines.iter().enumerate() {
        if let TripleQuoteMode::ExprString(kind) = state.triple_mode {
            formatted_lines.push(line.to_string());
            let mut active = Some(kind);
            let (opens, closes) = scan::scan_line_triple_and_braces(line, &mut active);
            state.triple_mode = match active {
                Some(k) => TripleQuoteMode::ExprString(k),
                None => TripleQuoteMode::None,
            };
            state.update_braces(opens, closes, false);
            continue;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            formatted_lines.push(String::new());
            continue;
        }

        if let Some(special_line) = try_format_triple_or_lyric_line(line, trimmed, &mut state) {
            formatted_lines.push(special_line);
            continue;
        }

        let (code_raw, comment_part) = split_code_and_comment(trimmed);
        let code_trimmed = code_raw.trim();
        if code_trimmed.is_empty() {
            let prefix = state.comment_indent_prefix();
            formatted_lines.push(format!("{prefix}{comment_part}"));
            continue;
        }

        let leading_closers = code_trimmed.chars().take_while(|&c| c == '}').count();
        let line_indent = state.indent_depth.saturating_sub(leading_closers);
        let in_unjoined_struct_call = !state.open_struct_paren_indents.is_empty();

        if state.pattern_state.bracket_depth == 0 && !in_unjoined_struct_call {
            if state.indent_depth == 0 && code_trimmed.starts_with("meter:") {
                if let Some(m) = pattern::extract_meter_from_line(code_trimmed) {
                    state.song_meter = m;
                }
            } else if state.indent_depth == 0 && code_trimmed.starts_with('#') {
                state.section_meter = pattern::extract_meter_from_line(code_trimmed);
            }
            let (m_num, m_den) = state.section_meter.unwrap_or(state.song_meter);
            state.pattern_state.set_meter(m_num, m_den);
        }

        let is_fn_header = starts_with_keyword(code_trimmed, "fn");
        let opens_awaiting_fn =
            state.fn_body_state == FnBodyState::AwaitingOpenBrace && code_trimmed.starts_with('{');
        let inside_fn_body = is_fn_header
            || opens_awaiting_fn
            || matches!(state.fn_body_state, FnBodyState::Inside { .. });

        let mut cleaned_code = strip_trailing_semicolon(code_trimmed);
        if !inside_fn_body {
            cleaned_code = remove_bare_terminal_hop(&cleaned_code);
        }
        cleaned_code = strip_trailing_semicolon(&cleaned_code);
        let initial_bracket_depth = state.pattern_state.bracket_depth;
        cleaned_code = normalize_operators(&cleaned_code, initial_bracket_depth);
        cleaned_code = canonical_order::normalize_singular_units(&cleaned_code);
        cleaned_code = canonical_order::prune_default_arguments(&cleaned_code);
        cleaned_code = pattern::format_patterns_with_lookahead(
            &cleaned_code,
            &ordered_lines[line_idx + 1..],
            &mut state.pattern_state,
        );

        let inside_pattern_line =
            initial_bracket_depth > 0 || state.pattern_state.bracket_depth > 0;
        let is_dot_cont = !inside_pattern_line
            && !in_unjoined_struct_call
            && call_layout::is_dot_method_continuation(&cleaned_code);
        let eff_indent_spaces =
            state.compute_effective_indent_spaces(line_indent, &cleaned_code, is_dot_cont);
        let eff_prefix = " ".repeat(eff_indent_spaces);

        if !inside_pattern_line
            && !in_unjoined_struct_call
            && let Some(laid_out) = call_layout::format_line_calls(
                &cleaned_code,
                &eff_prefix,
                comment_part,
                is_dot_cont,
            )
        {
            formatted_lines.extend(laid_out);
        } else {
            let final_line = if comment_part.is_empty() {
                format!("{eff_prefix}{cleaned_code}")
            } else if cleaned_code.is_empty() {
                format!("{eff_prefix}{comment_part}")
            } else {
                format!("{eff_prefix}{cleaned_code}  {comment_part}")
            };
            if final_line.contains('\n') {
                for subline in final_line.lines() {
                    formatted_lines.push(subline.to_string());
                }
            } else {
                formatted_lines.push(final_line);
            }
            if !inside_pattern_line {
                state.update_unjoined_struct_parens(&cleaned_code, eff_indent_spaces);
            }
        }

        let (opens, closes) = count_braces_outside_strings(code_trimmed);
        state.update_braces(opens, closes, is_fn_header);
    }

    // Step 3: Block-level column alignments, multi-bar pattern column alignment, and wrapping of
    // pattern rows wider than the line limit
    let aligned_lines = row_wrap::wrap_wide_single_row_patterns(
        &concat_layout::split_long_concat_lines(align_blocks_and_paragraphs(&formatted_lines)),
    );

    let mut result = aligned_lines.join("\n");
    if !result.ends_with('\n') {
        result.push('\n');
    }
    result
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FnBodyState {
    Outside,
    AwaitingOpenBrace,
    Inside { enter_depth: usize },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TripleQuoteMode {
    None,
    LyricBlock(scan::TripleQuoteKind),
    ExprString(scan::TripleQuoteKind),
}

struct FormatLoopState {
    indent_depth: usize,
    fn_body_state: FnBodyState,
    song_meter: (u32, u32),
    section_meter: Option<(u32, u32)>,
    pattern_state: pattern::PatternLayoutState,
    triple_mode: TripleQuoteMode,
    open_struct_paren_indents: Vec<usize>,
}

impl FormatLoopState {
    fn new() -> Self {
        Self {
            indent_depth: 0,
            fn_body_state: FnBodyState::Outside,
            song_meter: (4, 4),
            section_meter: None,
            pattern_state: pattern::PatternLayoutState::default(),
            triple_mode: TripleQuoteMode::None,
            open_struct_paren_indents: Vec::new(),
        }
    }

    fn comment_indent_prefix(&self) -> String {
        let spaces = match self.open_struct_paren_indents.last() {
            Some(&parent_spaces) => parent_spaces + call_layout::INDENT_SPACES,
            None => self.indent_depth * call_layout::INDENT_SPACES,
        };
        " ".repeat(spaces)
    }

    fn compute_effective_indent_spaces(
        &self,
        line_indent: usize,
        cleaned_code: &str,
        is_dot_cont: bool,
    ) -> usize {
        if let Some(&parent_spaces) = self.open_struct_paren_indents.last() {
            if cleaned_code.starts_with(')') {
                parent_spaces
            } else {
                parent_spaces + call_layout::INDENT_SPACES
            }
        } else if is_dot_cont {
            (line_indent + 1) * call_layout::INDENT_SPACES
        } else {
            line_indent * call_layout::INDENT_SPACES
        }
    }

    fn update_unjoined_struct_parens(&mut self, cleaned_code: &str, line_indent_spaces: usize) {
        let bytes = cleaned_code.as_bytes();
        let mut quote_char: Option<u8> = None;
        let mut paren_stack: Vec<usize> = Vec::new();
        let mut i = 0usize;
        while i < bytes.len() {
            if let Some(q) = quote_char {
                if bytes[i] == q && !is_escaped_quote(bytes, i) {
                    quote_char = None;
                }
                i += 1;
                continue;
            }
            let b = bytes[i];
            if matches!(b, b'"' | b'\'') && !is_escaped_quote(bytes, i) {
                quote_char = Some(b);
            } else if b == b'(' {
                paren_stack.push(i);
            } else if b == b')' && paren_stack.pop().is_none() {
                let next_len = self.open_struct_paren_indents.len().saturating_sub(1);
                self.open_struct_paren_indents.truncate(next_len);
            }
            i += 1;
        }
        if let Some(&open_idx) = paren_stack.last() {
            let char_col = cleaned_code[..open_idx].chars().count();
            if call_layout::is_struct_style_open_paren(cleaned_code, char_col) {
                self.open_struct_paren_indents.push(line_indent_spaces);
            }
        }
    }

    fn update_braces(&mut self, opens: usize, closes: usize, is_fn_header: bool) {
        if opens > 0 || closes > 0 {
            self.pattern_state.reset();
            self.open_struct_paren_indents.clear();
        }
        match self.fn_body_state {
            FnBodyState::Outside if is_fn_header => {
                if opens > closes {
                    self.fn_body_state = FnBodyState::Inside {
                        enter_depth: self.indent_depth,
                    };
                } else if opens == 0 && closes == 0 {
                    self.fn_body_state = FnBodyState::AwaitingOpenBrace;
                }
            }
            FnBodyState::AwaitingOpenBrace if opens > closes => {
                self.fn_body_state = FnBodyState::Inside {
                    enter_depth: self.indent_depth,
                };
            }
            FnBodyState::AwaitingOpenBrace if closes > 0 => {
                self.fn_body_state = FnBodyState::Outside;
            }
            _ => {}
        }
        self.indent_depth = (self.indent_depth + opens).saturating_sub(closes);
        if let FnBodyState::Inside { enter_depth } = self.fn_body_state
            && self.indent_depth <= enter_depth
        {
            self.fn_body_state = FnBodyState::Outside;
        }
        if self.indent_depth == 0 {
            self.section_meter = None;
            self.pattern_state
                .set_meter(self.song_meter.0, self.song_meter.1);
        }
    }
}

fn try_format_triple_or_lyric_line(
    raw_line: &str,
    trimmed: &str,
    state: &mut FormatLoopState,
) -> Option<String> {
    if let TripleQuoteMode::LyricBlock(kind) = state.triple_mode {
        let lyric_prefix = "    ".repeat(state.indent_depth + 1);
        let mut active = Some(kind);
        let (opens, closes) = scan::scan_line_triple_and_braces(raw_line, &mut active);
        state.triple_mode = match active {
            Some(k) => TripleQuoteMode::LyricBlock(k),
            None => TripleQuoteMode::None,
        };
        state.update_braces(opens, closes, false);
        return Some(format!("{lyric_prefix}{trimmed}"));
    }

    let (code_raw, comment_part) = split_code_and_comment(trimmed);
    let code_trimmed = code_raw.trim();

    if code_trimmed.starts_with("\"\"\"") || code_trimmed.starts_with("'''") {
        let lyric_prefix = "    ".repeat(state.indent_depth + 1);
        let final_line = if comment_part.is_empty() {
            format!("{lyric_prefix}{code_trimmed}")
        } else {
            format!("{lyric_prefix}{code_trimmed}  {comment_part}")
        };
        let mut active = None;
        let (opens, closes) = scan::scan_line_triple_and_braces(raw_line, &mut active);
        state.triple_mode = match active {
            Some(k) => TripleQuoteMode::LyricBlock(k),
            None => TripleQuoteMode::None,
        };
        state.update_braces(opens, closes, false);
        return Some(final_line);
    }

    if let Some((tq_idx, _)) = scan::find_triple_quote_outside_single_str(raw_line) {
        let leading_closers = trimmed.chars().take_while(|&c| c == '}').count();
        let line_indent = state.indent_depth.saturating_sub(leading_closers);
        let prefix_part = raw_line[..tq_idx].trim();
        let suffix_part = &raw_line[tq_idx..];
        let indent = "    ".repeat(line_indent);
        let cleaned_prefix = normalize_operators(prefix_part, state.pattern_state.bracket_depth);
        let mut active = None;
        let (opens, closes) = scan::scan_line_triple_and_braces(raw_line, &mut active);
        state.triple_mode = match active {
            Some(k) => TripleQuoteMode::ExprString(k),
            None => TripleQuoteMode::None,
        };
        let is_fn_header = starts_with_keyword(prefix_part, "fn");
        state.update_braces(opens, closes, is_fn_header);
        return Some(if cleaned_prefix.is_empty() {
            format!("{indent}{suffix_part}")
        } else {
            format!("{indent}{} {suffix_part}", cleaned_prefix.trim_end())
        });
    }

    if state.pattern_state.bracket_depth == 0
        && state.open_struct_paren_indents.is_empty()
        && code_trimmed.starts_with('"')
        && code_trimmed.ends_with('"')
    {
        let lyric_prefix = "    ".repeat(state.indent_depth + 1);
        return Some(if comment_part.is_empty() {
            format!("{lyric_prefix}{code_trimmed}")
        } else {
            format!("{lyric_prefix}{code_trimmed}  {comment_part}")
        });
    }

    None
}

/// Upgrades deprecated / legacy `Tona` syntax (SPEC Appendix B) and formats canonically.
#[must_use]
pub fn tona_fmt_fix(input: &str) -> String {
    let fixed = fix::apply_legacy_fixes(input);
    tona_fmt(&fixed)
}

fn try_align_keyword_block(
    lines: &[String],
    i: &mut usize,
    kw_space: &str,
    kw_brace: &str,
    align_fn: fn(&[String]) -> Vec<String>,
    out: &mut Vec<String>,
) -> bool {
    let trimmed = lines[*i].trim();
    if !((trimmed.starts_with(kw_space) || trimmed.starts_with(kw_brace)) && trimmed.contains('{'))
    {
        return false;
    }
    let (opens, closes) = count_braces_outside_strings(&lines[*i]);
    if opens <= closes {
        if kw_space == "mix " && split_code_and_comment(&lines[*i]).0.contains(';') {
            let expanded = fix::pipes_and_decls::expand_single_line_mix_block(&lines[*i]);
            if expanded.len() >= 2 {
                out.push(expanded[0].clone());
                out.extend(align_fn(&expanded[1..expanded.len() - 1]));
                out.push(expanded[expanded.len() - 1].clone());
                *i += 1;
                return true;
            }
        }
        out.push(lines[*i].clone());
        *i += 1;
        return true;
    }
    let mut block_lines = alloc::vec![lines[*i].clone()];
    *i += 1;
    while *i < lines.len() && !lines[*i].trim().starts_with('}') {
        block_lines.push(lines[*i].clone());
        *i += 1;
    }
    if *i < lines.len() {
        out.push(block_lines[0].clone());
        if kw_space == "mix " {
            let split_body =
                fix::pipes_and_decls::split_semicolon_mix_body_lines(&block_lines[1..]);
            out.extend(align_fn(&split_body));
        } else {
            out.extend(align_fn(&block_lines[1..]));
        }
        out.push(lines[*i].clone());
        *i += 1;
    } else {
        out.extend(block_lines);
    }
    true
}

fn align_blocks_and_paragraphs(lines: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;

    while i < lines.len() {
        if try_align_keyword_block(
            lines,
            &mut i,
            "mix ",
            "mix{",
            alignment::align_mix_block,
            &mut out,
        ) || try_align_keyword_block(
            lines,
            &mut i,
            "song ",
            "song{",
            alignment::align_song_block,
            &mut out,
        ) || try_align_keyword_block(
            lines,
            &mut i,
            "live ",
            "live{",
            alignment::align_live_block,
            &mut out,
        ) {
            continue;
        }
        let trimmed = lines[i].trim();

        // Section block `#section ... { ... }`
        if (trimmed.starts_with('#') || trimmed.starts_with("section ")) && trimmed.contains('{') {
            let (opens, closes) = count_braces_outside_strings(&lines[i]);
            if opens <= closes {
                out.push(lines[i].clone());
                i += 1;
                continue;
            }
            let mut block_lines = alloc::vec![lines[i].clone()];
            let mut sec_triple = None;
            let (init_o, init_c) = scan::scan_line_triple_and_braces(&lines[i], &mut sec_triple);
            let mut brace_depth = init_o.saturating_sub(init_c);
            i += 1;
            while i < lines.len() && brace_depth > 0 {
                let (o, c) = scan::scan_line_triple_and_braces(&lines[i], &mut sec_triple);
                brace_depth = (brace_depth + o).saturating_sub(c);
                if brace_depth == 0 {
                    break;
                }
                block_lines.push(lines[i].clone());
                i += 1;
            }
            if i < lines.len() {
                out.push(block_lines[0].clone());
                out.extend(alignment::align_pattern_lines(&block_lines[1..]));
                out.push(lines[i].clone());
                i += 1;
            } else {
                out.extend(block_lines);
            }
            continue;
        }

        // Paragraph of top-level declarations
        if is_top_level_declaration(trimmed) {
            let mut para_lines = Vec::new();
            let mut delim_depth = 0isize;
            let mut in_triple = None;
            while i < lines.len() {
                let line_trimmed = lines[i].trim();
                if line_trimmed.is_empty() && delim_depth <= 0 && in_triple.is_none() {
                    break;
                }
                if delim_depth > 0
                    || in_triple.is_some()
                    || is_top_level_declaration(line_trimmed)
                    || line_trimmed.starts_with('.')
                {
                    delim_depth = (delim_depth
                        + alignment::count_open_close_delims_with_triple(
                            &lines[i],
                            &mut in_triple,
                        ))
                    .max(0);
                    para_lines.push(lines[i].clone());
                    i += 1;
                } else {
                    break;
                }
            }
            out.extend(alignment::align_declarations_paragraph(&para_lines));
            continue;
        }

        out.push(lines[i].clone());
        i += 1;
    }

    let delim_aligned = alignment::align_multiline_delimiters(&out);
    bar_align::align_multibar_patterns(&delim_aligned)
}

fn is_top_level_declaration(trimmed: &str) -> bool {
    if trimmed.starts_with("//") || trimmed.starts_with('#') {
        return false;
    }
    if let Some(eq_pos) = trimmed.find('=') {
        let lhs = trimmed[..eq_pos].trim();
        let rhs = trimmed[eq_pos + 1..].trim();
        !lhs.is_empty()
            && !rhs.starts_with('>')
            && !rhs.starts_with('=')
            && lhs.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    } else {
        false
    }
}

#[must_use]
pub(crate) fn starts_with_keyword(code: &str, keyword: &str) -> bool {
    code.strip_prefix(keyword).is_some_and(|rest| {
        rest.is_empty()
            || rest
                .chars()
                .next()
                .is_some_and(|c| !c.is_ascii_alphanumeric() && c != '_')
    })
}

fn strip_trailing_semicolon(code: &str) -> String {
    code.trim_end().trim_end_matches(';').trim_end().to_string()
}

fn remove_bare_terminal_hop(code: &str) -> String {
    const TERMINAL_HOP_SUFFIXES: [&str; 8] = [
        "-> out",
        "->out",
        "-> master",
        "->master",
        "> out",
        ">out",
        "> master",
        ">master",
    ];
    let trimmed = code.trim_end();
    if trimmed.ends_with('\'')
        || trimmed.ends_with('"')
        || starts_with_keyword(trimmed, "if")
        || starts_with_keyword(trimmed, "return")
        || starts_with_keyword(trimmed, "while")
        || starts_with_keyword(trimmed, "for")
        || starts_with_keyword(trimmed, "assert")
    {
        return trimmed.to_string();
    }
    for suffix in TERMINAL_HOP_SUFFIXES {
        if let Some(stripped) = trimmed.strip_suffix(suffix) {
            let candidate = stripped.trim_end();
            if candidate.is_empty()
                || candidate.ends_with('-')
                || candidate.ends_with('~')
                || candidate.ends_with('=')
                || candidate.ends_with('>')
            {
                continue;
            }
            let rhs = candidate
                .split_once('=')
                .map_or(candidate, |(_, r)| r.trim());
            let starts_with_ctor = rhs.chars().next().is_some_and(|c| c.is_ascii_uppercase())
                && (rhs.contains('(') || rhs.contains('{'));
            let is_routing_expr = if suffix.starts_with("->") {
                candidate.contains("->") || starts_with_ctor || rhs.ends_with('}')
            } else {
                rhs.contains('>') || starts_with_ctor
            };
            if is_routing_expr {
                return candidate.to_string();
            }
        }
    }
    trimmed.to_string()
}

fn normalize_operators(code: &str, initial_bracket_depth: usize) -> String {
    let chars: Vec<char> = code.chars().collect();
    let mut out = String::with_capacity(code.len() + 8);
    let mut i = 0usize;
    let mut in_double = false;
    let mut in_single = false;
    let mut active_triple: Option<scan::TripleQuoteKind> = None;
    let mut bracket_depth = initial_bracket_depth;
    let mut angle_chord_depth = 0usize;

    while i < chars.len() {
        let ch = chars[i];
        if let Some(tk) = active_triple {
            if scan::triple_quote_char_at(&chars, i) == Some(tk) {
                active_triple = None;
                out.push_str(tk.delimiter());
                i += 3;
                continue;
            }
            out.push(ch);
            i += 1;
            continue;
        }
        if !in_double
            && !in_single
            && let Some(tk) = scan::triple_quote_char_at(&chars, i)
        {
            active_triple = Some(tk);
            out.push_str(tk.delimiter());
            i += 3;
            continue;
        }
        if !in_single && ch == '"' && !is_escaped_char_quote(&chars, i) {
            in_double = !in_double;
            out.push(ch);
            i += 1;
            continue;
        }
        if !in_double && ch == '\'' && !is_escaped_char_quote(&chars, i) {
            in_single = !in_single;
            out.push(ch);
            i += 1;
            continue;
        }
        if in_double || in_single {
            out.push(ch);
            i += 1;
            continue;
        }

        if ch == '[' {
            bracket_depth += 1;
            out.push(ch);
            i += 1;
            continue;
        }
        if ch == ']' {
            bracket_depth = bracket_depth.saturating_sub(1);
            out.push(ch);
            i += 1;
            continue;
        }

        // Inside bracket pattern, preserve spaces (pattern::format_patterns handles it)
        if bracket_depth > 0 {
            out.push(ch);
            i += 1;
            continue;
        }

        // Detect `<...>` chord cluster opening
        if ch == '<'
            && chars
                .get(i + 1)
                .is_some_and(|c| c.is_ascii_alphabetic() || *c == ' ' || *c == '#')
        {
            angle_chord_depth += 1;
            out.push(ch);
            i += 1;
            continue;
        }

        // Handle `->` (glide vs ramp/modulation)
        if ch == '-' && chars.get(i + 1) == Some(&'>') {
            let left_word = extract_preceding_token(&out);
            let right_word = extract_following_token(&chars, i + 2);
            let is_note_glide =
                is_note_or_locked_note(&left_word) && is_note_or_locked_note(&right_word);
            if is_note_glide {
                while out.ends_with(' ') {
                    out.pop();
                }
                out.push_str("->");
                i += 2;
                while i < chars.len() && chars[i] == ' ' {
                    i += 1;
                }
                continue;
            }
            if !out.ends_with(' ') && !out.is_empty() {
                out.push(' ');
            }
            out.push_str("-> ");
            i += 2;
            while i < chars.len() && chars[i] == ' ' {
                i += 1;
            }
            continue;
        }

        // Handle `>`
        if ch == '>' {
            let prev_ch = if i > 0 { chars[i - 1] } else { '\0' };
            let next_ch = chars.get(i + 1).copied().unwrap_or('\0');
            if angle_chord_depth > 0 {
                angle_chord_depth -= 1;
                out.push('>');
                i += 1;
                continue;
            }
            if prev_ch == '~'
                || prev_ch == '='
                || next_ch == '='
                || prev_ch == '>'
                || next_ch == '>'
                || prev_ch == '-'
            {
                out.push('>');
                i += 1;
                continue;
            }
            if !out.ends_with(' ') && !out.is_empty() {
                out.push(' ');
            }
            out.push_str("> ");
            i += 1;
            while i < chars.len() && chars[i] == ' ' {
                i += 1;
            }
            continue;
        }

        // Named values are `key: value` (SPEC §18 rule 6): exactly one space after the colon.
        if ch == NAMED_VALUE_COLON && is_named_value_colon(&out, &chars, i) {
            out.push(NAMED_VALUE_COLON);
            out.push(' ');
            i += 1;
            while i < chars.len() && chars[i] == ' ' {
                i += 1;
            }
            continue;
        }

        out.push(ch);
        i += 1;
    }

    out.trim_end().to_string()
}

/// Separator between a setting or argument name and its value (`bpm: 120`, `decay: 200ms`).
const NAMED_VALUE_COLON: char = ':';

/// Returns the identifier that ends `out` (`decay` in `Drum(#kick, decay`), or `""`.
fn trailing_identifier(out: &str) -> &str {
    let start = out
        .char_indices()
        .rev()
        .find(|&(_, c)| !(c.is_ascii_alphanumeric() || c == '_'))
        .map_or(0, |(idx, c)| idx + c.len_utf8());
    &out[start..]
}

/// True when the colon at `chars[colon_idx]` separates a name from its value, as opposed to a
/// step length on a note (`C4:2`) or a colon with nothing after it.
fn is_named_value_colon(out: &str, chars: &[char], colon_idx: usize) -> bool {
    let name = trailing_identifier(out);
    let starts_like_name = name
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
    if !starts_like_name || is_note_or_locked_note(name) {
        return false;
    }
    chars[colon_idx + 1..]
        .iter()
        .find(|c| **c != ' ')
        .is_some_and(|c| *c != NAMED_VALUE_COLON)
}

fn extract_preceding_token(out: &str) -> String {
    let trimmed = out.trim_end();
    let start = trimmed
        .char_indices()
        .rev()
        .find(|&(_, c)| c.is_whitespace() || matches!(c, '[' | '(' | '<' | ',' | ';'))
        .map_or(0, |(idx, c)| idx + c.len_utf8());
    trimmed[start..].to_string()
}

fn extract_following_token(chars: &[char], mut idx: usize) -> String {
    while idx < chars.len() && chars[idx].is_whitespace() {
        idx += 1;
    }
    let mut tok = String::new();
    while idx < chars.len()
        && !chars[idx].is_whitespace()
        && !matches!(chars[idx], ']' | ')' | '>' | ',' | ';')
    {
        tok.push(chars[idx]);
        idx += 1;
    }
    tok
}

fn is_note_or_locked_note(token: &str) -> bool {
    if token.is_empty() {
        return false;
    }
    let base = token
        .split([':', '@', '?', '('])
        .next()
        .unwrap_or(token)
        .trim_start_matches(['!', '~']);
    base.starts_with(|c: char| ('A'..='G').contains(&c))
        && base.chars().any(|c| c.is_ascii_digit())
        && parse_note(base).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tona_fmt_handles_single_line_section_and_blocks_without_panic() {
        let src = r#"let sub = PolySynth(cutoff: 160.hz, resonance: 0.25).autopan()
#drop 4.bars { sub[C2 _ C2 Eb2] }"#;
        let formatted = tona_fmt(src);
        assert!(formatted.contains("PolySynth(cutoff: 160hz, resonance: 0.25).autopan()"));
        assert!(formatted.contains("#drop 4bars"));
        assert!(formatted.contains("sub[C2 _ C2 Eb2]"));
    }

    #[test]
    fn test_fmt_idempotence_complex() {
        let src = r#"bpm: 120
lead = Saw(cutoff: 1250.hz, decay: 1500.ms, detune: 1cents).lpf(9000.hz).chorus(.5).reverb(mix: 2.0)
#drop 4.bars {
    lead [C3 _ Eb3 G3]
}
mix {
    lead -3.0.db
}
"#;
        let pass1 = tona_fmt(src);
        let pass2 = tona_fmt(&pass1);
        assert_eq!(pass1, pass2);
        assert!(pass1.contains("cutoff: 1.25khz, decay: 1.5s, detune: 1cent"));
        assert!(pass1.contains(".lpf(9khz)"));
        assert!(pass1.contains(".chorus(0.5)"));
        assert!(pass1.contains(".reverb(mix: 2)"));
        assert!(pass1.contains("-3db"));
    }

    #[test]
    fn single_dialect_rewrites_velocity_tuples_play_mastering_and_holds() {
        for (input, expected) in [
            ("lead [[F4, 0.84] [Ab4, 0.68]]", "lead [F4@0.84 Ab4@0.68]"),
            ("chop [[0, 0.9] [3, 0.5]]", "chop [0@0.9 3@0.5]"),
            ("bass.play([C2 _ G2 _])", "bass [C2 _ G2 _]"),
            ("mastering: deep_house", "mastering: #deep_house"),
            ("pad [pat, hold: 4.bars]", "pad pat * 4"),
            ("lead [[C4, hold: 4] [E4, hold: 8]]", "lead [C4:4 E4:8]"),
        ] {
            assert_eq!(fix::fix_deprecated_syntax(input), expected);
        }
    }

    #[test]
    fn struct_style_calls_expand_above_three_args_collapse_at_three_and_nest_cleanly() {
        let src = "\
preset GranularCloudPad = Granular(resample(PolySynth(voices: 4, waveform: #pad, slop: 0.24, cutoff: 2.8khz), dur: 1bar, notes: [C4:1bar]), size: 160ms, density: 44, position: 0.35, gain: 0.5).chorus(#dimension, mix: 0.22).reverb(#hall, decay: 2.8s, damp: 0.42, er_level: 0.2, mix: 0.28)
";
        let expected = "\
preset GranularCloudPad = Granular(
    resample(
        PolySynth(
            voices: 4,
            waveform: #pad,
            slop: 0.24,
            cutoff: 2.8khz,
        ),
        dur: 1bar,
        notes: [C4:1bar],
    ),
    size: 160ms,
    density: 44,
    position: 0.35,
    gain: 0.5,
)
    .chorus(#dimension, mix: 0.22)
    .reverb(
        #hall,
        decay: 2.8s,
        damp: 0.42,
        er_level: 0.2,
        mix: 0.28,
    )
";
        let pass1 = tona_fmt(src);
        assert_eq!(pass1, expected);
        assert_eq!(tona_fmt(&pass1), pass1, "must be strictly idempotent");

        // <= 3 args collapses back to compact single line.
        let multiline_three = r#"kick = Drum(
    #kick,
    punch: 0.85,
    decay: 220ms,
)
"#;
        assert_eq!(
            tona_fmt(multiline_three),
            "kick = Drum(#kick, punch: 0.85, decay: 220ms)\n"
        );
    }

    #[test]
    fn multibar_patterns_align_columns_with_bracket_and_pipe_and_preserve_compiled_events() {
        let unaligned = "\
bpm: 124
root: F3
scale: #minor

bass = Saw(cutoff: 320hz, decay: 200ms)

#verse 4bars {
    bass [F1 ~ _ F1  _ _ C2 _  F1 ~ _ F1  _ _ Eb2 _
         | Db1 ~ _ Db1  _ _ Ab1 _  Db1 ~ _ Db1  _ _ F1 _
         | Ab1 ~ _ Ab1  _ _ Eb2 _  Ab1 ~ _ Ab1  _ _ C2 _
         | Eb1 ~ _ Eb1  _ _ Bb1 _  Eb1 ~ _ Eb1  _ _ G1 _]
}
";
        let expected_bass = "\
    bass [ F1  ~ _ F1   _ _ C2  _  F1  ~ _ F1   _ _ Eb2 _
         | Db1 ~ _ Db1  _ _ Ab1 _  Db1 ~ _ Db1  _ _ F1  _
         | Ab1 ~ _ Ab1  _ _ Eb2 _  Ab1 ~ _ Ab1  _ _ C2  _
         | Eb1 ~ _ Eb1  _ _ Bb1 _  Eb1 ~ _ Eb1  _ _ G1  _ ]";

        let formatted = tona_fmt(unaligned);
        assert!(
            formatted.contains(expected_bass),
            "Expected aligned multi-bar pattern:\n{formatted}"
        );
        assert_eq!(tona_fmt(&formatted), formatted, "must be idempotent");

        let g_raw = crate::compile(unaligned).graph.expect("compile raw");
        let g_fmt = crate::compile(&formatted).graph.expect("compile formatted");
        let raw_events: Vec<_> = g_raw
            .events
            .iter()
            .map(|e| (e.time_in_beats, &e.target_id, &e.event_type, &e.params))
            .collect();
        let fmt_events: Vec<_> = g_fmt
            .events
            .iter()
            .map(|e| (e.time_in_beats, &e.target_id, &e.event_type, &e.params))
            .collect();
        assert_eq!(
            raw_events, fmt_events,
            "Multi-bar column alignment must produce bit-exact identical compiled events"
        );
        let mut rt_raw = crate::runtime::AudioRuntime::new(48_000.0);
        rt_raw.load_graph(g_raw, false);
        let pcm_raw = rt_raw.render_offline(1.0);
        let mut rt_fmt = crate::runtime::AudioRuntime::new(48_000.0);
        rt_fmt.load_graph(g_fmt, false);
        let pcm_fmt = rt_fmt.render_offline(1.0);
        assert_eq!(
            pcm_raw, pcm_fmt,
            "Multi-bar column alignment must produce bit-exact identical rendered audio"
        );
    }

    #[test]
    fn multibar_closing_line_step_parameter_locks_never_expand_into_struct_calls() {
        let src = "\
acid = [Eb3(cutoff: 1.2khz, res: 0.5)@0.9 _ _ _  Gb3(cutoff: 2.3khz, res: 0.74)@0.86 _ _ _  Bb3(cutoff: 3.1khz, res: 0.82)@0.92 _ _ _  Eb4(cutoff: 3.5khz, res: 0.86)@0.96 _ _ _
       | E3(cutoff: 2.9khz, res: 0.84)@0.92 _ _ _  Gb3(cutoff: 2.3khz, res: 0.74)@0.84 _ _ _  Bb3(cutoff: 3.2khz, res: 0.84)@0.92 _ _ _  Db4(cutoff: 3.6khz, res: 0.86)@0.96 _ _ _]
";
        let pass1 = tona_fmt(src);
        assert!(
            !pass1.contains("E3(\n"),
            "Step parameter locks inside multi-bar patterns must stay inline:\n{pass1}"
        );
        assert_eq!(tona_fmt(&pass1), pass1, "must be strictly idempotent");
    }
}
