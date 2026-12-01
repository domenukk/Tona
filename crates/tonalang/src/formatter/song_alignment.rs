//! Column alignment and row sorting for `song { }` and `live { }` blocks (`SPEC.md` §13.4, §18).

extern crate alloc;

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use super::alignment::{is_pos_token, is_valid_ident, split_line_and_comment};

struct TrackRow {
    track: String,
    pos: String,
    pos_val: f64,
    content: String,
    props: Vec<String>,
    leading_comments: Vec<String>,
    comment: String,
}

struct MarkerRow {
    pos: String,
    pos_val: f64,
    label: String,
    leading_comments: Vec<String>,
    comment: String,
}

struct SectionSongRow {
    formatted_code: String,
    leading_comments: Vec<String>,
    comment: String,
}

struct LaneSongRow {
    target: String,
    points_str: String,
    leading_comments: Vec<String>,
    comment: String,
}

struct LiveRow {
    line_idx: usize,
    sec: String,
    action: String,
    comment: String,
}

/// Orders and aligns columns in `song { }` block into the 4 groups of SPEC.md §13.4:
/// 1. Section rows (in time order)
/// 2. `marker` rows (sorted by position) + `loop`
/// 3. Track rows (and rest rows) grouped by track, with rest rows (`_`) before track rows so
///    section detachment rests never overlay explicit track clips, sorted by position
/// 4. Automation lanes (with `bpm` first)
#[must_use]
pub fn align_song_block(lines: &[String]) -> Vec<String> {
    let mut section_rows: Vec<SectionSongRow> = Vec::new();
    let mut marker_rows: Vec<MarkerRow> = Vec::new();
    let mut loop_rows: Vec<SectionSongRow> = Vec::new();
    let mut track_rows: Vec<TrackRow> = Vec::new();
    let mut lane_rows: Vec<LaneSongRow> = Vec::new();
    let mut pending_comments: Vec<String> = Vec::new();

    for line in lines {
        let (code, comment) = split_line_and_comment(line);
        let trimmed = code.trim();
        if trimmed.is_empty() {
            if !comment.is_empty() {
                pending_comments.push(format!("    {}", comment.trim()));
            }
            continue;
        }
        if trimmed.starts_with("//") {
            pending_comments.push(format!("    {trimmed}"));
            continue;
        }

        let tokens = tokenize_props_line(trimmed);
        if tokens.is_empty() {
            continue;
        }

        // 1. `marker <pos> "<label>"`
        if tokens[0] == "marker" && tokens.len() >= 3 {
            let (pos_str, next_idx, pos_val) = parse_song_pos_tokens(&tokens[1..]);
            let label = tokens[1 + next_idx..].join(" ");
            marker_rows.push(MarkerRow {
                pos: pos_str,
                pos_val,
                label,
                leading_comments: core::mem::take(&mut pending_comments),
                comment: comment.to_string(),
            });
            continue;
        }

        // 2. `loop <start>..<end> [off]`
        if tokens[0] == "loop" {
            loop_rows.push(SectionSongRow {
                formatted_code: tokens.join(" "),
                leading_comments: core::mem::take(&mut pending_comments),
                comment: comment.to_string(),
            });
            continue;
        }

        // 3. Section row (`#intro ...`, `17 #verse ...`, `1..5 #drop`, `1 + 2beats #drop`)
        let is_range_section_row =
            tokens.len() >= 2 && tokens[0].contains("..") && tokens[1].starts_with('#');
        let is_section_row = tokens[0].starts_with('#')
            || is_range_section_row
            || (tokens.len() >= 2 && tokens[1].starts_with('#') && is_pos_token(&tokens[0]))
            || (tokens.len() >= 4
                && tokens[1] == "+"
                && tokens[3].starts_with('#')
                && is_pos_token(&tokens[0]));
        if is_section_row {
            let formatted_code = if is_range_section_row {
                let head = format!("{} {}", tokens[0], tokens[1]);
                if tokens.len() > 2 {
                    format!("{head}  {}", tokens[2..].join("  "))
                } else {
                    head
                }
            } else {
                format_song_special_row(trimmed)
            };
            section_rows.push(SectionSongRow {
                formatted_code,
                leading_comments: core::mem::take(&mut pending_comments),
                comment: comment.to_string(),
            });
            continue;
        }

        // 4. Automation lane (`lead.cutoff 49: 400hz ...`, `bpm 65: 132 #step`, `meter 1: 4/4`)
        let is_lane_row = (tokens[0].contains('.') && !tokens[0].contains(".."))
            || tokens.iter().skip(1).any(|t| {
                t.split_once(':').is_some_and(|(lhs, _)| {
                    is_pos_token(lhs) || lhs.ends_with("beats") || lhs.ends_with("beat")
                })
            });
        if is_lane_row {
            let target = tokens[0].clone();
            let points_str = format_lane_points(&tokens[1..]);
            lane_rows.push(LaneSongRow {
                target,
                points_str,
                leading_comments: core::mem::take(&mut pending_comments),
                comment: comment.to_string(),
            });
            continue;
        }

        // 5. Track row or rest row (`<track> <pos> <content> [props]`)
        if is_valid_ident(&tokens[0]) && tokens.len() >= 3 {
            let (pos_str, next_rel_idx, pos_val) = parse_song_pos_tokens(&tokens[1..]);
            let content_idx = 1 + next_rel_idx;
            if !pos_str.is_empty() && content_idx < tokens.len() {
                let track = tokens[0].clone();
                let mut content = tokens[content_idx].clone();
                if content == "." {
                    content = "_".to_string();
                }
                let mut props = Vec::new();
                for tok in &tokens[content_idx + 1..] {
                    if !is_default_prop(tok) {
                        props.push(tok.clone());
                    }
                }
                track_rows.push(TrackRow {
                    track,
                    pos: pos_str,
                    pos_val,
                    content,
                    props,
                    leading_comments: core::mem::take(&mut pending_comments),
                    comment: comment.to_string(),
                });
                continue;
            }
        }

        section_rows.push(SectionSongRow {
            formatted_code: format_song_special_row(trimmed),
            leading_comments: core::mem::take(&mut pending_comments),
            comment: comment.to_string(),
        });
    }

    let mut out = Vec::new();

    // Group 1: Section rows
    for row in section_rows {
        out.extend(row.leading_comments);
        if row.comment.is_empty() {
            out.push(format!("    {}", row.formatted_code));
        } else {
            out.push(format!("    {}  {}", row.formatted_code, row.comment));
        }
    }

    // Group 2: `marker` rows (sorted by position) + `loop`
    marker_rows.sort_by(|a, b| a.pos_val.total_cmp(&b.pos_val));
    let max_marker_pos_w = marker_rows
        .iter()
        .map(|m| m.pos.len())
        .fold(0usize, usize::max);
    for m in marker_rows {
        out.extend(m.leading_comments);
        let code_part = format!("    marker {:<max_marker_pos_w$} {}", m.pos, m.label);
        if m.comment.is_empty() {
            out.push(code_part);
        } else {
            out.push(format!("{code_part}  {}", m.comment));
        }
    }
    for l in loop_rows {
        out.extend(l.leading_comments);
        if l.comment.is_empty() {
            out.push(format!("    {}", l.formatted_code));
        } else {
            out.push(format!("    {}  {}", l.formatted_code, l.comment));
        }
    }

    // Group 3: Track rows grouped by track (in first-seen order), with Rest (`_`) rows placed
    // before non-rest TrackRows on the same track so section-detachment rests never chop clips!
    if !track_rows.is_empty() {
        let mut track_order: Vec<String> = Vec::new();
        for r in &track_rows {
            if !track_order.contains(&r.track) {
                track_order.push(r.track.clone());
            }
        }
        track_rows.sort_by(|a, b| {
            let ta = track_order
                .iter()
                .position(|t| t == &a.track)
                .unwrap_or(track_order.len());
            let tb = track_order
                .iter()
                .position(|t| t == &b.track)
                .unwrap_or(track_order.len());
            let a_is_rest = a.content == "_";
            let b_is_rest = b.content == "_";
            ta.cmp(&tb)
                .then_with(|| b_is_rest.cmp(&a_is_rest))
                .then_with(|| a.pos_val.total_cmp(&b.pos_val))
        });

        let max_track_len = track_rows
            .iter()
            .map(|r| r.track.len())
            .fold(0usize, usize::max);
        let max_pos_len = track_rows
            .iter()
            .map(|r| r.pos.len())
            .fold(0usize, usize::max);
        let max_content_len = track_rows
            .iter()
            .map(|r| r.content.len())
            .fold(0usize, usize::max);

        let track_w = max_track_len + 2;
        let pos_w = max_pos_len + 2;
        let content_w = max_content_len + 2;

        for r in track_rows {
            out.extend(r.leading_comments);
            let code_part = if r.props.is_empty() {
                format!("    {:<track_w$}{:<pos_w$}{}", r.track, r.pos, r.content)
            } else {
                let props_str = r.props.join("  ");
                format!(
                    "    {:<track_w$}{:<pos_w$}{:<content_w$}{props_str}",
                    r.track, r.pos, r.content
                )
            };
            if r.comment.is_empty() {
                out.push(code_part);
            } else {
                out.push(format!("{code_part}  {}", r.comment));
            }
        }
    }

    // Group 4: Automation lanes (with `bpm` first)
    if !lane_rows.is_empty() {
        lane_rows.sort_by_key(|l| !l.target.eq_ignore_ascii_case("bpm"));
        let max_target_len = lane_rows
            .iter()
            .map(|l| l.target.len())
            .fold(0usize, usize::max);
        let target_w = max_target_len + 2;

        for l in lane_rows {
            out.extend(l.leading_comments);
            let code_part = format!("    {:<target_w$}{}", l.target, l.points_str);
            if l.comment.is_empty() {
                out.push(code_part);
            } else {
                out.push(format!("{code_part}  {}", l.comment));
            }
        }
    }

    out.extend(pending_comments);
    out
}

fn parse_song_pos_tokens(tokens: &[String]) -> (String, usize, f64) {
    if tokens.is_empty() {
        return (String::new(), 0, 0.0);
    }
    if tokens.len() >= 3 && tokens[1] == "+" && is_pos_token(&tokens[0]) {
        let base = tokens[0].parse::<f64>().unwrap_or(0.0);
        let off_str = tokens[2]
            .trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '.')
            .trim();
        let off = off_str.parse::<f64>().unwrap_or(0.0);
        return (
            format!("{} + {}", tokens[0], tokens[2]),
            3,
            base + off * 0.25,
        );
    }
    if is_pos_token(&tokens[0]) {
        let val = tokens[0].parse::<f64>().unwrap_or(0.0);
        return (tokens[0].clone(), 1, val);
    }
    (String::new(), 0, 0.0)
}

fn format_lane_points(tokens: &[String]) -> String {
    let mut points: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < tokens.len() {
        if i + 2 < tokens.len() && tokens[i + 1] == "+" && tokens[i + 2].contains(':') {
            let mut pt = format!("{} + {}", tokens[i], tokens[i + 2]);
            i += 3;
            if i < tokens.len() && tokens[i].starts_with('#') {
                if tokens[i] != "#smooth" {
                    pt.push(' ');
                    pt.push_str(&tokens[i]);
                }
                i += 1;
            }
            points.push(pt);
        } else if tokens[i].starts_with('#') {
            if tokens[i] != "#smooth" {
                if let Some(last) = points.last_mut() {
                    last.push(' ');
                    last.push_str(&tokens[i]);
                } else {
                    points.push(tokens[i].clone());
                }
            }
            i += 1;
        } else {
            let mut pt = tokens[i].clone();
            i += 1;
            if i < tokens.len() && tokens[i].starts_with('#') {
                if tokens[i] != "#smooth" {
                    pt.push(' ');
                    pt.push_str(&tokens[i]);
                }
                i += 1;
            }
            points.push(pt);
        }
    }
    points.join("  ")
}

/// Aligns columns in `live { }` block.
#[must_use]
pub fn align_live_block(lines: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut rows = Vec::new();

    for (i, line) in lines.iter().enumerate() {
        let (code, comment) = split_line_and_comment(line);
        let trimmed = code.trim();
        if trimmed.is_empty() {
            if comment.is_empty() {
                out.push(String::new());
            } else {
                out.push(format!("    {}", comment.trim()));
            }
            continue;
        }

        if trimmed.starts_with("launch:") {
            if comment.is_empty() {
                out.push(format!("    {trimmed}"));
            } else {
                out.push(format!("    {trimmed}  {comment}"));
            }
            continue;
        }

        if trimmed.starts_with('#') {
            let tokens: Vec<&str> = trimmed.split_whitespace().collect();
            let sec_part = tokens[0].to_string();
            let rest_part = tokens[1..].join(" ");
            rows.push(LiveRow {
                line_idx: i,
                sec: sec_part,
                action: rest_part,
                comment: comment.to_string(),
            });
            out.push(String::new());
            continue;
        }

        if comment.is_empty() {
            out.push(format!("    {trimmed}"));
        } else {
            out.push(format!("    {trimmed}  {comment}"));
        }
    }

    if !rows.is_empty() {
        let max_sec_len = rows.iter().map(|r| r.sec.len()).fold(0usize, usize::max);
        let col_w = (max_sec_len + 2).max(9);

        for r in rows {
            let code_part = if r.action.is_empty() {
                format!("    {}", r.sec)
            } else {
                format!("    {:<col_w$}{}", r.sec, r.action)
            };
            let final_line = if r.comment.is_empty() {
                code_part
            } else {
                format!("{code_part}  {}", r.comment)
            };
            out[r.line_idx] = final_line;
        }
    }

    out
}

/// Tokenizes a line into logical properties, keeping `key: val` (and optional fade `#curve`) as a single unit.
pub(crate) fn tokenize_props_line(s: &str) -> Vec<String> {
    let raw_tokens = tokenize_raw_words(s);
    let mut props = Vec::new();
    let mut i = 0;

    while i < raw_tokens.len() {
        let tok = &raw_tokens[i];
        if tok.ends_with(':') && i + 1 < raw_tokens.len() {
            let val = &raw_tokens[i + 1];
            let mut combined = format!("{tok} {val}");
            i += 2;
            if matches!(tok.as_str(), "fade_in:" | "fade_out:")
                && i < raw_tokens.len()
                && raw_tokens[i].starts_with('#')
            {
                if raw_tokens[i] != "#smooth" {
                    combined.push(' ');
                    combined.push_str(&raw_tokens[i]);
                }
                i += 1;
            }
            props.push(combined);
        } else {
            props.push(tok.clone());
            i += 1;
        }
    }

    props
}

pub(crate) fn tokenize_raw_words(s: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        if chars[i] == '"' {
            let start = i;
            i += 1;
            while i < chars.len() && (chars[i] != '"' || super::is_escaped_char_quote(&chars, i)) {
                i += 1;
            }
            if i < chars.len() {
                i += 1;
            }
            tokens.push(chars[start..i].iter().collect());
            continue;
        }
        let start = i;
        while i < chars.len() && !chars[i].is_whitespace() {
            i += 1;
        }
        tokens.push(chars[start..i].iter().collect());
    }

    tokens
}

fn format_song_special_row(trimmed: &str) -> String {
    let tokens = tokenize_props_line(trimmed);
    if tokens.is_empty() {
        return String::new();
    }

    if tokens[0].starts_with('#') {
        if tokens.len() == 1 {
            return tokens[0].clone();
        }
        let has_repeat =
            tokens[1].starts_with('x') && tokens[1][1..].chars().all(|c| c.is_ascii_digit());
        if has_repeat {
            if tokens.len() == 2 {
                return format!("{} {}", tokens[0], tokens[1]);
            }
            let rest = tokens[2..].join("  ");
            return format!("{} {}  {rest}", tokens[0], tokens[1]);
        }
        let sec = &tokens[0];
        let rest = tokens[1..].join("  ");
        return format!("{sec}  {rest}");
    }

    if is_pos_token(&tokens[0]) && tokens.len() >= 2 && tokens[1].starts_with('#') {
        let pos = &tokens[0];
        let sec = &tokens[1];
        if tokens.len() == 2 {
            return format!("{pos} {sec}");
        }
        let has_repeat =
            tokens[2].starts_with('x') && tokens[2][1..].chars().all(|c| c.is_ascii_digit());
        if has_repeat {
            if tokens.len() == 3 {
                return format!("{pos} {sec} {}", tokens[2]);
            }
            let rest = tokens[3..].join("  ");
            return format!("{pos} {sec} {}  {rest}", tokens[2]);
        }
        let rest = tokens[2..].join("  ");
        return format!("{pos} {sec}  {rest}");
    }

    if tokens[0] == "marker" || tokens[0] == "loop" {
        return tokens.join(" ");
    }

    if tokens[0].contains('.') {
        let lane = &tokens[0];
        let rest = format_lane_points(&tokens[1..]);
        return format!("{lane}  {rest}");
    }

    tokens.join("  ")
}

pub(crate) fn is_default_prop(tok: &str) -> bool {
    matches!(
        tok,
        "gain: 0.db"
            | "gain: 0.0.db"
            | "gain: 0db"
            | "gain: 0.0db"
            | "gain: 0"
            | "pan: 0"
            | "pan: 0.0"
            | "from: 0.beats"
            | "from: 0.beat"
            | "from: 0beats"
            | "from: 0beat"
            | "from: 0"
            | "fade_in: 0.beats"
            | "fade_in: 0.beat"
            | "fade_in: 0beats"
            | "fade_in: 0beat"
            | "fade_in: 0"
            | "#smooth"
            | "curve: #smooth"
    )
}
