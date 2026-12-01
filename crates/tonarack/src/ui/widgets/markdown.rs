use bevy::prelude::*;

use crate::ui::theme::Theme;

/// Component marker for text nodes spawned by the markdown renderer.
#[derive(Component, Debug, Default)]
pub struct MarkdownText;

/// A styled span of text within a line.
#[derive(Debug)]
pub struct MarkdownSpan {
    /// The text content of the span.
    pub text: String,
    /// The font handle used for this span.
    pub font: Handle<Font>,
    /// The font size.
    pub font_size: f32,
    /// The color of the text.
    pub color: Color,
}

/// Renderable line data parsed from markdown.
#[derive(Debug)]
pub struct MarkdownLine {
    /// The spans containing the text content of the line.
    pub spans: Vec<MarkdownSpan>,
    /// The margin around the parsed line (row).
    pub margin: UiRect,
}

/// Crisp technical sapphire ink on light sheets (automatically remapped to warm amber in Dark Mode).
pub const INLINE_CODE_COLOR: Color = Color::srgb(0.10, 0.30, 0.58);

const HEADER_1_SIZE: f32 = 24.0;
const HEADER_2_SIZE: f32 = 20.0;
const BODY_SIZE: f32 = 14.0;
const CODE_FONT_SIZE: f32 = 13.0;
const CODE_LINE_MARGIN: f32 = 1.0;
const HEADER_1_MARGIN: f32 = 10.0;
const HEADER_2_MARGIN: f32 = 5.0;
const BODY_MARGIN: f32 = 2.0;

/// Parses markdown content into renderable line data scaled by `font_scale`.
#[must_use]
pub fn parse_markdown_lines(
    content: &str,
    asset_server: &AssetServer,
    font_scale: f32,
) -> Vec<MarkdownLine> {
    let safe_scale = if font_scale.is_finite() && font_scale > 0.0 {
        font_scale
    } else {
        1.0
    };
    let font_header = asset_server.load(Theme::font_main());
    let font_body = asset_server.load(Theme::font_main());
    let font_mono = asset_server.load(Theme::font_mono());

    let mut lines = Vec::new();
    let mut in_code_block = false;

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_code_block = !in_code_block;
            continue;
        }

        if in_code_block {
            lines.push(make_code_line(line, &font_mono, safe_scale));
            continue;
        }

        if trimmed.is_empty() {
            continue;
        }

        let (raw_text, font, font_size, color, margin) =
            resolve_line_style(trimmed, &font_header, &font_body, safe_scale);

        let text_to_parse = if trimmed.starts_with("- ") {
            format!("• {raw_text}")
        } else {
            raw_text.to_string()
        };

        let spans = parse_inline_spans(&text_to_parse, &font, font_size, color, &font_mono);
        lines.push(MarkdownLine {
            spans,
            margin: UiRect::bottom(margin),
        });
    }
    lines
}

fn make_code_line(line: &str, font_mono: &Handle<Font>, font_scale: f32) -> MarkdownLine {
    MarkdownLine {
        spans: vec![MarkdownSpan {
            text: line.to_string(),
            font: font_mono.clone(),
            font_size: CODE_FONT_SIZE * font_scale,
            color: INLINE_CODE_COLOR,
        }],
        margin: UiRect::bottom(Val::Px(CODE_LINE_MARGIN * font_scale)),
    }
}

fn resolve_line_style<'a>(
    line_content: &'a str,
    font_header: &Handle<Font>,
    font_body: &Handle<Font>,
    font_scale: f32,
) -> (&'a str, Handle<Font>, f32, Color, Val) {
    if let Some(header) = line_content.strip_prefix("# ") {
        (
            header,
            font_header.clone(),
            HEADER_1_SIZE * font_scale,
            Theme::INK_PRIMARY,
            Val::Px(HEADER_1_MARGIN * font_scale),
        )
    } else if let Some(header) = line_content.strip_prefix("## ") {
        (
            header,
            font_header.clone(),
            HEADER_2_SIZE * font_scale,
            Theme::INK_PRIMARY,
            Val::Px(HEADER_2_MARGIN * font_scale),
        )
    } else if let Some(bullet) = line_content.strip_prefix("- ") {
        (
            bullet,
            font_body.clone(),
            BODY_SIZE * font_scale,
            Theme::INK_SECONDARY,
            Val::Px(BODY_MARGIN * font_scale),
        )
    } else {
        (
            line_content,
            font_body.clone(),
            BODY_SIZE * font_scale,
            Theme::INK_SECONDARY,
            Val::Px(BODY_MARGIN * font_scale),
        )
    }
}

#[derive(Clone, Copy)]
struct SpanBaseStyle<'a> {
    base_font: &'a Handle<Font>,
    mono_font: &'a Handle<Font>,
    size: f32,
    color: Color,
}

fn parse_inline_spans(
    text: &str,
    base_font: &Handle<Font>,
    base_size: f32,
    base_color: Color,
    mono_font: &Handle<Font>,
) -> Vec<MarkdownSpan> {
    let style = SpanBaseStyle {
        base_font,
        mono_font,
        size: base_size,
        color: base_color,
    };
    let mut spans = Vec::new();
    let mut chars = text.char_indices().peekable();
    let mut current_offset = 0;

    while let Some(&(i, c)) = chars.peek() {
        if c == '`' {
            flush_text_span(
                &mut spans,
                &text[current_offset..i],
                base_font,
                base_size,
                base_color,
            );
            let (next_offset, is_terminal) = push_code_span(&mut spans, text, &mut chars, i, style);
            current_offset = next_offset;
            if is_terminal {
                return spans;
            }
            continue;
        }

        if c == '*' && text[i..].starts_with("**") {
            flush_text_span(
                &mut spans,
                &text[current_offset..i],
                base_font,
                base_size,
                base_color,
            );
            let (next_offset, is_terminal) =
                push_bold_spans(&mut spans, text, &mut chars, i, style);
            current_offset = next_offset;
            if is_terminal {
                return spans;
            }
            continue;
        }

        chars.next();
    }

    flush_text_span(
        &mut spans,
        &text[current_offset..],
        base_font,
        base_size,
        base_color,
    );
    spans
}

fn flush_text_span(
    spans: &mut Vec<MarkdownSpan>,
    slice: &str,
    font: &Handle<Font>,
    size: f32,
    color: Color,
) {
    if !slice.is_empty() {
        spans.push(MarkdownSpan {
            text: slice.to_string(),
            font: font.clone(),
            font_size: size,
            color,
        });
    }
}

fn push_code_span(
    spans: &mut Vec<MarkdownSpan>,
    text: &str,
    chars: &mut std::iter::Peekable<std::str::CharIndices>,
    open_idx: usize,
    style: SpanBaseStyle<'_>,
) -> (usize, bool) {
    chars.next(); // Skip opening `
    let content_start = open_idx + 1;

    let mut close_idx = None;
    while let Some(&(j, c2)) = chars.peek() {
        chars.next();
        if c2 == '`' {
            close_idx = Some(j);
            break;
        }
    }

    if let Some(close) = close_idx {
        spans.push(MarkdownSpan {
            text: text[content_start..close].to_string(),
            font: style.mono_font.clone(),
            font_size: style.size,
            color: INLINE_CODE_COLOR,
        });
        (close + 1, false)
    } else {
        spans.push(MarkdownSpan {
            text: text[open_idx..].to_string(),
            font: style.base_font.clone(),
            font_size: style.size,
            color: style.color,
        });
        (text.len(), true)
    }
}

/// Parses `**...**`, rendering nested inline `` `code` `` runs as monospace [`INLINE_CODE_COLOR`] spans.
fn push_bold_spans(
    spans: &mut Vec<MarkdownSpan>,
    text: &str,
    chars: &mut std::iter::Peekable<std::str::CharIndices>,
    open_idx: usize,
    style: SpanBaseStyle<'_>,
) -> (usize, bool) {
    chars.next(); // Skip first *
    chars.next(); // Skip second *
    let content_start = open_idx + 2;

    let mut in_nested_code = false;
    let mut close_idx = None;
    while let Some(&(j, c2)) = chars.peek() {
        if c2 == '`' {
            in_nested_code = !in_nested_code;
            chars.next();
            continue;
        }
        if !in_nested_code && c2 == '*' && text[j..].starts_with("**") {
            close_idx = Some(j);
            chars.next();
            chars.next();
            break;
        }
        chars.next();
    }

    let Some(close) = close_idx else {
        spans.push(MarkdownSpan {
            text: text[open_idx..].to_string(),
            font: style.base_font.clone(),
            font_size: style.size,
            color: style.color,
        });
        return (text.len(), true);
    };

    let inner = &text[content_start..close];
    push_bold_inner_with_code(spans, inner, style);
    (close + 2, false)
}

fn push_bold_inner_with_code(spans: &mut Vec<MarkdownSpan>, inner: &str, style: SpanBaseStyle<'_>) {
    let mut cursor = 0usize;
    while let Some(rel_open) = inner[cursor..].find('`') {
        let tick_open = cursor + rel_open;
        let code_start = tick_open + 1;
        if let Some(rel_close) = inner[code_start..].find('`') {
            let tick_close = code_start + rel_close;
            flush_text_span(
                spans,
                &inner[cursor..tick_open],
                style.base_font,
                style.size,
                Theme::INK_PRIMARY,
            );
            spans.push(MarkdownSpan {
                text: inner[code_start..tick_close].to_string(),
                font: style.mono_font.clone(),
                font_size: style.size,
                color: INLINE_CODE_COLOR,
            });
            cursor = tick_close + 1;
        } else {
            break;
        }
    }
    flush_text_span(
        spans,
        &inner[cursor..],
        style.base_font,
        style.size,
        Theme::INK_PRIMARY,
    );
}

/// Spawns a list of text nodes to render markdown content with word wrapping.
pub fn spawn_markdown(
    commands: &mut Commands,
    parent: Entity,
    content: &str,
    asset_server: &AssetServer,
) {
    let lines = parse_markdown_lines(content, asset_server, 1.0);
    commands.entity(parent).with_children(|p| {
        for line in lines {
            let Some((first, rest)) = line.spans.split_first() else {
                continue;
            };
            p.spawn((
                Node {
                    width: Val::Percent(100.0),
                    margin: line.margin,
                    ..default()
                },
                Text::new(first.text.clone()),
                TextFont {
                    font: bevy::text::FontSource::Handle(first.font.clone()),
                    font_size: bevy::text::FontSize::Px(first.font_size),
                    ..default()
                },
                TextColor(first.color),
                MarkdownText,
            ))
            .with_children(|text_parent| {
                for span in rest {
                    text_parent.spawn((
                        bevy::prelude::TextSpan::new(span.text.clone()),
                        TextFont {
                            font: bevy::text::FontSource::Handle(span.font.clone()),
                            font_size: bevy::text::FontSize::Px(span.font_size),
                            ..default()
                        },
                        TextColor(span.color),
                        MarkdownText,
                    ));
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_make_code_line_applies_font_scale_and_calm_inline_code_color() {
        let scale = 0.85_f32;
        let line = make_code_line("let gain = 0.5;", &Handle::default(), scale);
        assert_eq!(line.spans.len(), 1);
        assert!(
            (line.spans[0].font_size - CODE_FONT_SIZE * scale).abs() < 1e-4,
            "Code line font size must scale by font_scale ({scale}), got {}",
            line.spans[0].font_size
        );
        assert_eq!(line.spans[0].color, INLINE_CODE_COLOR);
        assert_eq!(
            line.margin,
            UiRect::bottom(Val::Px(CODE_LINE_MARGIN * scale))
        );
    }

    #[test]
    fn test_parse_inline_spans_renders_nested_code_inside_bold() {
        let base_font = Handle::<Font>::default();
        let mono_font = Handle::<Font>::default();
        let spans = parse_inline_spans(
            "Uses **Preset `PolySynthPatch` state** cleanly",
            &base_font,
            BODY_SIZE,
            Theme::INK_SECONDARY,
            &mono_font,
        );
        let texts: Vec<&str> = spans.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(
            texts,
            vec!["Uses ", "Preset ", "PolySynthPatch", " state", " cleanly"]
        );
        assert_eq!(spans[1].color, Theme::INK_PRIMARY);
        assert_eq!(spans[2].color, INLINE_CODE_COLOR);
        assert_eq!(spans[3].color, Theme::INK_PRIMARY);
        for span in &spans {
            assert!(!span.text.contains('`'));
        }
    }
}
