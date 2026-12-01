//! `CommonMark` + GitHub-Flavored Markdown parser built on `pulldown-cmark`, lowering events
//! into the pure `#![no_std]` [`vut_core::MarkdownDocument`] IR.

use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd,
};
use vut_core::{
    MarkdownAlertKind, MarkdownAlign, MarkdownBlock, MarkdownDocument, MarkdownFrontmatter,
    MarkdownHeadingLevel, MarkdownInline, MarkdownListItem, split_frontmatter, split_template_tags,
};

const fn map_heading(level: HeadingLevel) -> MarkdownHeadingLevel {
    match level {
        HeadingLevel::H1 => MarkdownHeadingLevel::H1,
        HeadingLevel::H2 => MarkdownHeadingLevel::H2,
        HeadingLevel::H3 => MarkdownHeadingLevel::H3,
        HeadingLevel::H4 => MarkdownHeadingLevel::H4,
        HeadingLevel::H5 => MarkdownHeadingLevel::H5,
        HeadingLevel::H6 => MarkdownHeadingLevel::H6,
    }
}

const fn map_alert(kind: BlockQuoteKind) -> MarkdownAlertKind {
    match kind {
        BlockQuoteKind::Note => MarkdownAlertKind::Note,
        BlockQuoteKind::Tip => MarkdownAlertKind::Tip,
        BlockQuoteKind::Important => MarkdownAlertKind::Important,
        BlockQuoteKind::Warning => MarkdownAlertKind::Warning,
        BlockQuoteKind::Caution => MarkdownAlertKind::Caution,
    }
}

const fn map_align(align: Alignment) -> MarkdownAlign {
    match align {
        Alignment::None => MarkdownAlign::None,
        Alignment::Left => MarkdownAlign::Left,
        Alignment::Center => MarkdownAlign::Center,
        Alignment::Right => MarkdownAlign::Right,
    }
}

enum InlineFrame {
    Strong(Vec<MarkdownInline>),
    Emphasis(Vec<MarkdownInline>),
    Strikethrough(Vec<MarkdownInline>),
    Link {
        destination: String,
        title: String,
        children: Vec<MarkdownInline>,
    },
}

impl InlineFrame {
    const fn children_mut(&mut self) -> &mut Vec<MarkdownInline> {
        match self {
            Self::Strong(v)
            | Self::Emphasis(v)
            | Self::Strikethrough(v)
            | Self::Link { children: v, .. } => v,
        }
    }

    fn finish(self) -> MarkdownInline {
        match self {
            Self::Strong(v) => MarkdownInline::Strong(v),
            Self::Emphasis(v) => MarkdownInline::Emphasis(v),
            Self::Strikethrough(v) => MarkdownInline::Strikethrough(v),
            Self::Link {
                destination,
                title,
                children,
            } => MarkdownInline::Link {
                label: children,
                destination,
                title,
            },
        }
    }
}

enum BlockFrame {
    Root(Vec<MarkdownBlock>),
    Heading {
        level: MarkdownHeadingLevel,
        inlines: Vec<MarkdownInline>,
    },
    Paragraph(Vec<MarkdownInline>),
    CodeBlock {
        language: Option<String>,
        code: String,
    },
    BlockQuote {
        alert: Option<MarkdownAlertKind>,
        blocks: Vec<MarkdownBlock>,
    },
    List {
        ordered_start: Option<u64>,
        items: Vec<MarkdownListItem>,
    },
    ListItem {
        checked: Option<bool>,
        blocks: Vec<MarkdownBlock>,
        loose_inlines: Vec<MarkdownInline>,
    },
    Table {
        alignments: Vec<MarkdownAlign>,
        headers: Vec<Vec<MarkdownInline>>,
        rows: Vec<Vec<Vec<MarkdownInline>>>,
        in_head: bool,
        current_row: Vec<Vec<MarkdownInline>>,
        current_cell: Option<Vec<MarkdownInline>>,
    },
}

struct ParserBuilder {
    blocks: Vec<BlockFrame>,
    inlines: Vec<InlineFrame>,
    highlight_template_tags: bool,
}

impl ParserBuilder {
    fn new(highlight_template_tags: bool) -> Self {
        Self {
            blocks: vec![BlockFrame::Root(Vec::new())],
            inlines: Vec::new(),
            highlight_template_tags,
        }
    }

    fn push_inline(&mut self, span: MarkdownInline) {
        if let Some(top) = self.inlines.last_mut() {
            top.children_mut().push(span);
            return;
        }
        match self.blocks.last_mut() {
            Some(
                BlockFrame::Heading { inlines, .. }
                | BlockFrame::Paragraph(inlines)
                | BlockFrame::ListItem {
                    loose_inlines: inlines,
                    ..
                },
            ) => inlines.push(span),
            Some(BlockFrame::Table {
                current_cell: Some(cell),
                ..
            }) => cell.push(span),
            Some(BlockFrame::CodeBlock { code, .. }) => match span {
                MarkdownInline::Text(s)
                | MarkdownInline::Code(s)
                | MarkdownInline::TemplateTag(s) => code.push_str(&s),
                MarkdownInline::SoftBreak | MarkdownInline::HardBreak => code.push('\n'),
                _ => {}
            },
            _ => {}
        }
    }

    fn push_block(&mut self, block: MarkdownBlock) {
        match self.blocks.last_mut() {
            Some(BlockFrame::Root(v) | BlockFrame::BlockQuote { blocks: v, .. }) => v.push(block),
            Some(BlockFrame::ListItem {
                blocks,
                loose_inlines,
                ..
            }) => {
                if !loose_inlines.is_empty() {
                    let spans = core::mem::take(loose_inlines);
                    blocks.push(MarkdownBlock::Paragraph(spans));
                }
                blocks.push(block);
            }
            _ => {
                if let Some(BlockFrame::Root(v)) = self.blocks.first_mut() {
                    v.push(block);
                }
            }
        }
    }

    fn handle_start(&mut self, tag: Tag<'_>) {
        match tag {
            Tag::Heading { level, .. } => self.blocks.push(BlockFrame::Heading {
                level: map_heading(level),
                inlines: Vec::new(),
            }),
            Tag::Paragraph => self.blocks.push(BlockFrame::Paragraph(Vec::new())),
            Tag::CodeBlock(kind) => {
                let language = match kind {
                    CodeBlockKind::Fenced(lang) => {
                        let first = lang.split_whitespace().next().unwrap_or("");
                        if first.is_empty() {
                            None
                        } else {
                            Some(first.to_owned())
                        }
                    }
                    CodeBlockKind::Indented => None,
                };
                self.blocks.push(BlockFrame::CodeBlock {
                    language,
                    code: String::new(),
                });
            }
            Tag::BlockQuote(kind) => self.blocks.push(BlockFrame::BlockQuote {
                alert: kind.map(map_alert),
                blocks: Vec::new(),
            }),
            Tag::List(start) => self.blocks.push(BlockFrame::List {
                ordered_start: start,
                items: Vec::new(),
            }),
            Tag::Item => self.blocks.push(BlockFrame::ListItem {
                checked: None,
                blocks: Vec::new(),
                loose_inlines: Vec::new(),
            }),
            Tag::Table(aligns) => self.blocks.push(BlockFrame::Table {
                alignments: aligns.into_iter().map(map_align).collect(),
                headers: Vec::new(),
                rows: Vec::new(),
                in_head: false,
                current_row: Vec::new(),
                current_cell: None,
            }),
            Tag::TableHead => {
                if let Some(BlockFrame::Table {
                    in_head,
                    current_row,
                    ..
                }) = self.blocks.last_mut()
                {
                    *in_head = true;
                    current_row.clear();
                }
            }
            Tag::TableRow => {
                if let Some(BlockFrame::Table { current_row, .. }) = self.blocks.last_mut() {
                    current_row.clear();
                }
            }
            Tag::TableCell => {
                if let Some(BlockFrame::Table { current_cell, .. }) = self.blocks.last_mut() {
                    *current_cell = Some(Vec::new());
                }
            }
            Tag::Strong => self.inlines.push(InlineFrame::Strong(Vec::new())),
            Tag::Emphasis => self.inlines.push(InlineFrame::Emphasis(Vec::new())),
            Tag::Strikethrough => self.inlines.push(InlineFrame::Strikethrough(Vec::new())),
            Tag::Link {
                dest_url, title, ..
            }
            | Tag::Image {
                dest_url, title, ..
            } => self.inlines.push(InlineFrame::Link {
                destination: dest_url.into_string(),
                title: title.into_string(),
                children: Vec::new(),
            }),
            _ => {}
        }
    }

    fn handle_table_end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::TableCell => {
                if let Some(BlockFrame::Table {
                    current_cell,
                    current_row,
                    ..
                }) = self.blocks.last_mut()
                    && let Some(cell) = current_cell.take()
                {
                    current_row.push(cell);
                }
            }
            TagEnd::TableHead => {
                if let Some(BlockFrame::Table {
                    in_head,
                    headers,
                    current_row,
                    ..
                }) = self.blocks.last_mut()
                {
                    *headers = core::mem::take(current_row);
                    *in_head = false;
                }
            }
            TagEnd::TableRow => {
                if let Some(BlockFrame::Table {
                    in_head,
                    rows,
                    current_row,
                    ..
                }) = self.blocks.last_mut()
                    && !*in_head
                {
                    rows.push(core::mem::take(current_row));
                }
            }
            TagEnd::Table => {
                if let Some(BlockFrame::Table {
                    alignments,
                    headers,
                    rows,
                    ..
                }) = self.blocks.pop()
                {
                    self.push_block(MarkdownBlock::Table {
                        headers,
                        alignments,
                        rows,
                    });
                }
            }
            _ => {}
        }
    }

    fn handle_end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Strong
            | TagEnd::Emphasis
            | TagEnd::Strikethrough
            | TagEnd::Link
            | TagEnd::Image => {
                if let Some(frame) = self.inlines.pop() {
                    self.push_inline(frame.finish());
                }
            }
            TagEnd::Heading(_) => {
                if let Some(BlockFrame::Heading { level, inlines }) = self.blocks.pop() {
                    self.push_block(MarkdownBlock::Heading {
                        level,
                        content: inlines,
                    });
                }
            }
            TagEnd::Paragraph => {
                if let Some(BlockFrame::Paragraph(inlines)) = self.blocks.pop() {
                    self.push_block(MarkdownBlock::Paragraph(inlines));
                }
            }
            TagEnd::CodeBlock => {
                if let Some(BlockFrame::CodeBlock { language, code }) = self.blocks.pop() {
                    let trimmed = code.trim_end_matches('\n').to_owned();
                    self.push_block(MarkdownBlock::CodeBlock {
                        language,
                        code: trimmed,
                    });
                }
            }
            TagEnd::BlockQuote(_) => {
                if let Some(BlockFrame::BlockQuote { alert, blocks }) = self.blocks.pop() {
                    self.push_block(MarkdownBlock::BlockQuote { alert, blocks });
                }
            }
            TagEnd::List(_) => {
                if let Some(BlockFrame::List {
                    ordered_start,
                    items,
                }) = self.blocks.pop()
                {
                    self.push_block(MarkdownBlock::List {
                        ordered_start,
                        items,
                    });
                }
            }
            TagEnd::Item => {
                if let Some(BlockFrame::ListItem {
                    checked,
                    mut blocks,
                    loose_inlines,
                }) = self.blocks.pop()
                {
                    if !loose_inlines.is_empty() {
                        blocks.push(MarkdownBlock::Paragraph(loose_inlines));
                    }
                    if let Some(BlockFrame::List { items, .. }) = self.blocks.last_mut() {
                        items.push(MarkdownListItem { checked, blocks });
                    }
                }
            }
            TagEnd::TableCell | TagEnd::TableHead | TagEnd::TableRow | TagEnd::Table => {
                self.handle_table_end(tag);
            }
            _ => {}
        }
    }

    fn handle_event(&mut self, event: Event<'_>) {
        match event {
            Event::Start(tag) => self.handle_start(tag),
            Event::End(tag) => self.handle_end(tag),
            Event::Text(text) => {
                if matches!(self.blocks.last(), Some(BlockFrame::CodeBlock { .. })) {
                    self.push_inline(MarkdownInline::Text(text.into_string()));
                } else if self.highlight_template_tags {
                    for span in split_template_tags(&text) {
                        self.push_inline(span);
                    }
                } else {
                    self.push_inline(MarkdownInline::Text(text.into_string()));
                }
            }
            Event::Code(code) => self.push_inline(MarkdownInline::Code(code.into_string())),
            Event::SoftBreak => self.push_inline(MarkdownInline::SoftBreak),
            Event::HardBreak => self.push_inline(MarkdownInline::HardBreak),
            Event::Rule => self.push_block(MarkdownBlock::ThematicBreak),
            Event::TaskListMarker(checked) => {
                if let Some(BlockFrame::ListItem { checked: slot, .. }) = self.blocks.last_mut() {
                    *slot = Some(checked);
                }
            }
            _ => {}
        }
    }

    fn finish(mut self) -> Vec<MarkdownBlock> {
        if let Some(BlockFrame::Root(blocks)) = self.blocks.drain(..).next() {
            blocks
        } else {
            Vec::new()
        }
    }
}

fn parse_markdown_body(body: &str, highlight_template_tags: bool) -> Vec<MarkdownBlock> {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_GFM
        | Options::ENABLE_SMART_PUNCTUATION;
    let parser = Parser::new_ext(body, options);
    let mut builder = ParserBuilder::new(highlight_template_tags);
    for event in parser {
        builder.handle_event(event);
    }
    builder.finish()
}

/// Parses `CommonMark` + GFM text (including optional YAML frontmatter) into a typed
/// [`MarkdownDocument`].
#[must_use]
pub fn parse_markdown(source: &str) -> MarkdownDocument {
    let (fm, body) = split_frontmatter(source);
    let frontmatter = fm.map(|raw| MarkdownFrontmatter {
        raw: raw.trim().to_owned(),
        template: None,
    });
    MarkdownDocument {
        frontmatter,
        blocks: parse_markdown_body(body, false),
    }
}

/// Parses Markdown text while additionally tokenizing `{{ expr }}` and `{% directive %}` spans
/// into [`MarkdownInline::TemplateTag`] for live `.tmpl.md` template inspection.
#[must_use]
pub fn parse_markdown_template_body(body: &str) -> Vec<MarkdownBlock> {
    let mut cleaned = String::with_capacity(body.len());
    for line in body.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if let Some(after_gt) = trimmed.strip_prefix('>') {
            let directive = after_gt.trim_start();
            if directive.starts_with("{%") {
                cleaned.push_str(directive);
                continue;
            }
        }
        cleaned.push_str(line);
    }
    parse_markdown_body(&cleaned, true)
}
