//! Pure `#![no_std]` + `alloc` Markdown document IR, frontmatter metadata, and optional
//! `md-tmpl` template compilation/rendering bridge.
//!
//! Concrete CommonMark/GFM parsing and Bevy UI widget rendering live in `vut::widgets::markdown`
//! behind the optional `markdown` (and `md-tmpl`) Cargo features so apps that do not display rich
//! documents pay zero binary size or dependency overhead.

#[cfg(feature = "md-tmpl")]
pub mod md_tmpl_bridge;

use alloc::{string::String, vec::Vec};

#[cfg(feature = "md-tmpl")]
pub use md_tmpl_bridge::{
    MdTmplContext, MdTmplRenderError, MdTmplTemplate, MdTmplValue, parse_md_tmpl_header,
    render_md_tmpl_typed, render_md_tmpl_with_context,
};
use serde::{Deserialize, Serialize};

/// Semantic heading level (`H1`–`H6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum MarkdownHeadingLevel {
    /// Level 1 document title (`#`).
    H1,
    /// Level 2 section heading (`##`).
    H2,
    /// Level 3 subsection heading (`###`).
    H3,
    /// Level 4 heading (`####`).
    H4,
    /// Level 5 heading (`#####`).
    H5,
    /// Level 6 heading (`######`).
    H6,
}

impl MarkdownHeadingLevel {
    /// Returns the numeric heading level `1..=6`.
    #[must_use]
    pub const fn as_u8(self) -> u8 {
        match self {
            Self::H1 => 1,
            Self::H2 => 2,
            Self::H3 => 3,
            Self::H4 => 4,
            Self::H5 => 5,
            Self::H6 => 6,
        }
    }
}

/// GitHub-Flavored Markdown alert callout kind (`> [!NOTE]`, `> [!TIP]`, etc.).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MarkdownAlertKind {
    /// Informational callout (`[!NOTE]`).
    Note,
    /// Helpful suggestion (`[!TIP]`).
    Tip,
    /// Key requirement (`[!IMPORTANT]`).
    Important,
    /// Potential pitfall (`[!WARNING]`).
    Warning,
    /// High-risk caution (`[!CAUTION]`).
    Caution,
}

impl MarkdownAlertKind {
    /// Short human-readable callout banner title.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Note => "Note",
            Self::Tip => "Tip",
            Self::Important => "Important",
            Self::Warning => "Warning",
            Self::Caution => "Caution",
        }
    }
}

/// Horizontal column alignment in a GFM pipe table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
pub enum MarkdownAlign {
    /// Default alignment (follows active `TextDirection`).
    #[default]
    None,
    /// Explicitly left-aligned.
    Left,
    /// Explicitly centered.
    Center,
    /// Explicitly right-aligned.
    Right,
}

/// Named type alias declared in a `.tmpl.md` `types:` frontmatter block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MdTmplTypeEntry {
    /// Type alias name (e.g., `"Priority"`).
    pub name: String,
    /// Canonical type definition string (e.g., `"enum(Critical, High, Medium, Low)"`).
    pub definition: String,
}

/// Typed parameter declared in a `.tmpl.md` `params:` frontmatter block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MdTmplParamEntry {
    /// Parameter identifier.
    pub name: String,
    /// Canonical `md-tmpl` type signature (e.g., `"str"`, `"list(name = str, urgency = Priority)"`).
    pub type_expr: String,
    /// Whether this parameter declares a default value.
    pub has_default: bool,
    /// Whether an explicit `| sanitize(...)` policy is attached to this parameter.
    pub has_sanitize_policy: bool,
}

/// Typed metadata extracted from an `md-tmpl` `.tmpl.md` YAML frontmatter header.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MdTmplHeader {
    /// Optional template name (`name:`).
    pub name: Option<String>,
    /// Optional template description (`description:`).
    pub description: Option<String>,
    /// Declared named type aliases (`types:`), sorted deterministically by name.
    pub types: Vec<MdTmplTypeEntry>,
    /// Declared typed parameters (`params:`), preserving declaration order.
    pub params: Vec<MdTmplParamEntry>,
    /// Number of declared file-scoped `consts:`.
    pub consts_count: usize,
    /// `true` when rendered with bound data, `false` when displaying an unbound template preview.
    pub rendered: bool,
}

/// Optional YAML frontmatter attached to a [`MarkdownDocument`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MarkdownFrontmatter {
    /// Raw YAML block content (without opening/closing `---` fences).
    pub raw: String,
    /// Parsed `md-tmpl` typed header when available.
    pub template: Option<MdTmplHeader>,
}

/// Inline styled span within a Markdown paragraph, heading, list item, or table cell.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MarkdownInline {
    /// Plain text run.
    Text(String),
    /// Bold / strong emphasis (`**...**`).
    Strong(Vec<Self>),
    /// Italic / emphasis (`*...*`).
    Emphasis(Vec<Self>),
    /// GFM strikethrough (`~~...~~`).
    Strikethrough(Vec<Self>),
    /// Monospace inline code span (`` `...` ``).
    Code(String),
    /// Interactive hyperlink (`[label](destination)`).
    Link {
        /// Visible inline link text.
        label: Vec<Self>,
        /// Target URL or URI.
        destination: String,
        /// Optional tooltip title.
        title: String,
    },
    /// Template placeholder/directive token (`{{ expr }}` or `{% ... %}`) shown in `.tmpl.md` previews.
    TemplateTag(String),
    /// Soft line break (rendered as space).
    SoftBreak,
    /// Explicit hard line break.
    HardBreak,
}

/// Item inside an ordered, unordered, or GFM task list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkdownListItem {
    /// `Some(true)` for `[x]`, `Some(false)` for `[ ]`, `None` for standard list items.
    pub checked: Option<bool>,
    /// Nested block content of this list item.
    pub blocks: Vec<MarkdownBlock>,
}

/// Block-level element inside a [`MarkdownDocument`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MarkdownBlock {
    /// Heading (`#`..`######`).
    Heading {
        /// Heading rank.
        level: MarkdownHeadingLevel,
        /// Inline heading runs.
        content: Vec<MarkdownInline>,
    },
    /// Standard text paragraph.
    Paragraph(Vec<MarkdownInline>),
    /// Fenced or indented code block.
    CodeBlock {
        /// Optional language tag (e.g., `"rust"`, `"toml"`, `"wgsl"`).
        language: Option<String>,
        /// Literal code body.
        code: String,
    },
    /// Blockquote or GitHub Alert callout (`> [!NOTE]`, `> [!TIP]`, etc.).
    BlockQuote {
        /// Present when this quote is a GitHub Alert callout.
        alert: Option<MarkdownAlertKind>,
        /// Nested blocks inside the quote.
        blocks: Vec<Self>,
    },
    /// Ordered (`Some(start)`) or unordered (`None`) list.
    List {
        /// Starting index for ordered lists (`Some(1)` for `1.`), `None` for bullet lists.
        ordered_start: Option<u64>,
        /// List entries.
        items: Vec<MarkdownListItem>,
    },
    /// GFM pipe table.
    Table {
        /// Column header cells.
        headers: Vec<Vec<MarkdownInline>>,
        /// Per-column alignments.
        alignments: Vec<MarkdownAlign>,
        /// Body rows.
        rows: Vec<Vec<Vec<MarkdownInline>>>,
    },
    /// Horizontal rule (`---`).
    ThematicBreak,
}

/// Parsed, strongly-typed Markdown (and optional `md-tmpl`) document ready for rendering or
/// screen-reader / search text projection.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MarkdownDocument {
    /// Optional YAML / `md-tmpl` frontmatter metadata.
    pub frontmatter: Option<MarkdownFrontmatter>,
    /// Ordered top-level Markdown blocks.
    pub blocks: Vec<MarkdownBlock>,
}

impl MarkdownDocument {
    /// Projects the document to clean plain text for `AccessKit` narration, indexing, or search.
    #[must_use]
    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        for block in &self.blocks {
            push_block_plain_text(block, &mut out);
        }
        out.trim().into()
    }
}

/// Projects inline spans into plain unformatted text.
#[must_use]
pub fn inlines_plain_text(inlines: &[MarkdownInline]) -> String {
    let mut out = String::new();
    push_inlines_plain_text(inlines, &mut out);
    out
}

fn push_inlines_plain_text(inlines: &[MarkdownInline], out: &mut String) {
    for span in inlines {
        match span {
            MarkdownInline::Text(s) | MarkdownInline::Code(s) | MarkdownInline::TemplateTag(s) => {
                out.push_str(s);
            }
            MarkdownInline::Strong(inner)
            | MarkdownInline::Emphasis(inner)
            | MarkdownInline::Strikethrough(inner)
            | MarkdownInline::Link { label: inner, .. } => push_inlines_plain_text(inner, out),
            MarkdownInline::SoftBreak => out.push(' '),
            MarkdownInline::HardBreak => out.push('\n'),
        }
    }
}

fn push_block_plain_text(block: &MarkdownBlock, out: &mut String) {
    match block {
        MarkdownBlock::Heading { content, .. } | MarkdownBlock::Paragraph(content) => {
            push_inlines_plain_text(content, out);
            out.push('\n');
        }
        MarkdownBlock::CodeBlock { code, .. } => {
            out.push_str(code);
            if !code.ends_with('\n') {
                out.push('\n');
            }
        }
        MarkdownBlock::BlockQuote { alert, blocks } => {
            if let Some(kind) = alert {
                out.push_str(kind.label());
                out.push_str(": ");
            }
            for b in blocks {
                push_block_plain_text(b, out);
            }
        }
        MarkdownBlock::List { items, .. } => {
            for item in items {
                for b in &item.blocks {
                    push_block_plain_text(b, out);
                }
            }
        }
        MarkdownBlock::Table { headers, rows, .. } => {
            for (idx, cell) in headers.iter().enumerate() {
                if idx > 0 {
                    out.push_str(" | ");
                }
                push_inlines_plain_text(cell, out);
            }
            out.push('\n');
            for row in rows {
                for (idx, cell) in row.iter().enumerate() {
                    if idx > 0 {
                        out.push_str(" | ");
                    }
                    push_inlines_plain_text(cell, out);
                }
                out.push('\n');
            }
        }
        MarkdownBlock::ThematicBreak => out.push_str("---\n"),
    }
}

/// Splits leading YAML frontmatter delimited by `---` lines from a Markdown document.
///
/// Returns `(Some(frontmatter_body), markdown_body)` when valid leading frontmatter is found,
/// or `(None, source)` otherwise.
#[must_use]
pub fn split_frontmatter(source: &str) -> (Option<&str>, &str) {
    let trimmed = source.strip_prefix('\u{feff}').unwrap_or(source);
    let after_open = if let Some(rest) = trimmed.strip_prefix("---\r\n") {
        rest
    } else if let Some(rest) = trimmed.strip_prefix("---\n") {
        rest
    } else {
        return (None, source);
    };

    let mut offset = 0usize;
    for line in after_open.split_inclusive('\n') {
        let bare = line.trim_end_matches(['\r', '\n']);
        if bare == "---" {
            let fm = after_open.get(..offset).unwrap_or("");
            let body = after_open.get(offset + line.len()..).unwrap_or("");
            return (Some(fm), body);
        }
        offset += line.len();
    }
    if after_open.get(offset..).map(str::trim) == Some("---") {
        let fm = after_open.get(..offset).unwrap_or("");
        return (Some(fm), "");
    }
    (None, source)
}

/// Splits raw text into alternating [`MarkdownInline::Text`] and [`MarkdownInline::TemplateTag`]
/// segments whenever `{{ ... }}` or `{% ... %}` `md-tmpl` directives are encountered.
#[must_use]
pub fn split_template_tags(text: &str) -> Vec<MarkdownInline> {
    let mut out = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let next_expr = rest.find("{{");
        let next_ctrl = rest.find("{%");
        let (start, close_delim) = match (next_expr, next_ctrl) {
            (Some(a), Some(b)) if a <= b => (a, "}}"),
            (_, Some(b)) => (b, "%}"),
            (Some(a), None) => (a, "}}"),
            (None, None) => {
                out.push(MarkdownInline::Text(String::from(rest)));
                break;
            }
        };
        if start > 0
            && let Some(prefix) = rest.get(..start)
        {
            out.push(MarkdownInline::Text(String::from(prefix)));
        }
        let after_open = rest.get(start + 2..).unwrap_or("");
        if let Some(end_rel) = after_open.find(close_delim) {
            let token_end = start + 2 + end_rel + 2;
            if let Some(tag) = rest.get(start..token_end) {
                out.push(MarkdownInline::TemplateTag(String::from(tag)));
            }
            rest = rest.get(token_end..).unwrap_or("");
        } else {
            if let Some(tail) = rest.get(start..) {
                out.push(MarkdownInline::Text(String::from(tail)));
            }
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;

    #[test]
    fn split_frontmatter_handles_lf_crlf_and_absent() {
        let src = "---\nname: demo\n---\n# Hello\n";
        let (fm, body) = split_frontmatter(src);
        assert_eq!(fm, Some("name: demo\n"));
        assert_eq!(body, "# Hello\n");

        let crlf = "---\r\nname: demo\r\n---\r\nBody";
        let (fm2, body2) = split_frontmatter(crlf);
        assert_eq!(fm2, Some("name: demo\r\n"));
        assert_eq!(body2, "Body");

        let plain = "# No frontmatter\n---\nHorizontal rule";
        assert_eq!(split_frontmatter(plain), (None, plain));
    }

    #[test]
    fn split_template_tags_isolates_expressions_and_directives() {
        let spans = split_template_tags("Hello {{ user.name }}! {% if ok %}yes{% /if %}");
        assert_eq!(
            spans,
            vec![
                MarkdownInline::Text(String::from("Hello ")),
                MarkdownInline::TemplateTag(String::from("{{ user.name }}")),
                MarkdownInline::Text(String::from("! ")),
                MarkdownInline::TemplateTag(String::from("{% if ok %}")),
                MarkdownInline::Text(String::from("yes")),
                MarkdownInline::TemplateTag(String::from("{% /if %}")),
            ]
        );
    }

    #[test]
    fn plain_text_projects_headings_alerts_and_tables() {
        let doc = MarkdownDocument {
            frontmatter: None,
            blocks: vec![
                MarkdownBlock::Heading {
                    level: MarkdownHeadingLevel::H1,
                    content: vec![MarkdownInline::Text(String::from("Guide"))],
                },
                MarkdownBlock::BlockQuote {
                    alert: Some(MarkdownAlertKind::Tip),
                    blocks: vec![MarkdownBlock::Paragraph(vec![MarkdownInline::Text(
                        String::from("Use opt-in features."),
                    )])],
                },
            ],
        };
        let text = doc.plain_text();
        assert!(text.contains("Guide"));
        assert!(text.contains("Tip: Use opt-in features."));
    }
}
