//! Optional `CommonMark` / GFM Markdown and `md-tmpl` renderer widget (`MarkdownView`).
//!
//! Enabled via `features = ["markdown"]` (`CommonMark` + GFM tables, task lists, GitHub alert
//! callouts, copyable code blocks, interactive links) and `features = ["md-tmpl"]` (native
//! `.tmpl.md` typed frontmatter schema cards, template previews, and prompt-injection-safe live
//! rendering via `md-tmpl-core`).

pub mod parser;
mod render;
#[cfg(test)]
mod tests;

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
pub use parser::{parse_markdown, parse_markdown_template_body};
#[cfg(feature = "md-tmpl")]
use serde::Serialize;
pub use vut_core::{
    MarkdownAlertKind, MarkdownAlign, MarkdownBlock, MarkdownDocument, MarkdownFrontmatter,
    MarkdownHeadingLevel, MarkdownInline, MarkdownListItem, MdTmplHeader, MdTmplParamEntry,
    MdTmplTypeEntry,
};
#[cfg(feature = "md-tmpl")]
pub use vut_core::{
    MdTmplContext, MdTmplRenderError, MdTmplTemplate, MdTmplValue, parse_md_tmpl_header,
    render_md_tmpl_typed, render_md_tmpl_with_context,
};

use crate::{
    accessibility::A11yNode,
    environment::VutEnvironment,
    style::{HasModifier, Modifier},
    widget::Widget,
};

/// Message emitted when a user clicks or keyboard-activates a hyperlink inside [`MarkdownView`].
#[derive(Message, Debug, Clone, PartialEq, Eq)]
pub struct MarkdownLinkClicked {
    /// Owning [`MarkdownView`] entity.
    pub view: Entity,
    /// Link URL / URI destination.
    pub destination: String,
    /// Visible link label text.
    pub label: String,
}

/// Message emitted when a user clicks a fenced code block's Copy button inside [`MarkdownView`].
#[derive(Message, Debug, Clone, PartialEq, Eq)]
pub struct MarkdownCodeCopied {
    /// Owning [`MarkdownView`] entity.
    pub view: Entity,
    /// Optional code fence language tag (e.g., `"rust"`).
    pub language: Option<String>,
    /// Literal copied snippet text (also written to [`crate::VutClipboard`]).
    pub code: String,
}

/// Live ECS state attached to a spawned [`MarkdownView`].
#[derive(Component, Debug, Clone)]
pub struct MarkdownViewState {
    /// Parsed structured Markdown document.
    pub document: MarkdownDocument,
    /// Whether YAML / `md-tmpl` frontmatter header cards are rendered.
    pub show_frontmatter: bool,
    /// Compact spacing mode (for tooltips, HUD codex panels, or chat bubbles).
    pub compact: bool,
}

/// Theme-tokenized `CommonMark` / GFM and optional `md-tmpl` document renderer widget.
///
/// Supports headings (`H1`–`H6`), rich inline typography (`TextSpan`), interactive hyperlinks
/// ([`MarkdownLinkClicked`]), GitHub Alert callouts (`[!NOTE]`, `[!TIP]`, `[!IMPORTANT]`,
/// `[!WARNING]`, `[!CAUTION]`), ordered/unordered/task lists, copyable fenced code blocks
/// ([`MarkdownCodeCopied`] + [`crate::VutClipboard`]), GFM pipe tables, and (with
/// `feature = "md-tmpl"`) direct `.tmpl.md` typed rendering & schema inspection.
#[derive(Debug, Clone)]
pub struct MarkdownView {
    /// Parsed document IR.
    pub document: MarkdownDocument,
    /// Optional accessible region title.
    pub label: String,
    /// Show YAML / `md-tmpl` frontmatter header card above the body.
    pub show_frontmatter: bool,
    /// Compact vertical spacing preset.
    pub compact: bool,
    /// Style modifier.
    pub modifier: Modifier,
}

impl MarkdownView {
    /// Parses and creates a [`MarkdownView`] from raw `CommonMark` / GFM Markdown text
    /// (including pre-rendered output from `md_tmpl::include_template!` `params.render()`).
    #[must_use]
    pub fn new(markdown: impl AsRef<str>) -> Self {
        Self::from_document(parse_markdown(markdown.as_ref()))
    }

    /// Creates a [`MarkdownView`] directly from a pre-parsed `#![no_std]` [`MarkdownDocument`].
    #[must_use]
    pub fn from_document(document: MarkdownDocument) -> Self {
        let show_frontmatter = document
            .frontmatter
            .as_ref()
            .is_some_and(|fm| fm.template.is_some());
        Self {
            document,
            label: "Markdown document".to_owned(),
            show_frontmatter,
            compact: false,
            modifier: Modifier::new(),
        }
    }

    /// Compiles and renders an `md-tmpl` `.tmpl.md` template using a dynamic [`MdTmplContext`],
    /// preserving the typed frontmatter schema card alongside the sanitized rendered Markdown.
    ///
    /// # Errors
    /// Returns [`MdTmplRenderError`] if template compilation, type checking, or rendering fails.
    #[cfg(feature = "md-tmpl")]
    pub fn from_md_tmpl(source: &str, ctx: &MdTmplContext) -> Result<Self, MdTmplRenderError> {
        let (header, rendered) = render_md_tmpl_with_context(source, ctx)?;
        let mut doc = parse_markdown(&rendered);
        let raw_fm = vut_core::split_frontmatter(source)
            .0
            .unwrap_or("")
            .trim()
            .to_owned();
        doc.frontmatter = Some(MarkdownFrontmatter {
            raw: raw_fm,
            template: Some(header),
        });
        Ok(Self::from_document(doc))
    }

    /// Compiles and renders an `md-tmpl` `.tmpl.md` template using any `#[derive(Serialize)]`
    /// Rust struct, preserving the typed frontmatter schema card alongside the rendered Markdown.
    ///
    /// # Errors
    /// Returns [`MdTmplRenderError`] if serialization, compilation, type checking, or rendering fails.
    #[cfg(feature = "md-tmpl")]
    pub fn from_md_tmpl_typed<T: Serialize + 'static>(
        source: &str,
        params: &T,
    ) -> Result<Self, MdTmplRenderError> {
        let (header, rendered) = render_md_tmpl_typed(source, params)?;
        let mut doc = parse_markdown(&rendered);
        let raw_fm = vut_core::split_frontmatter(source)
            .0
            .unwrap_or("")
            .trim()
            .to_owned();
        doc.frontmatter = Some(MarkdownFrontmatter {
            raw: raw_fm,
            template: Some(header),
        });
        Ok(Self::from_document(doc))
    }

    /// Parses an unbound `md-tmpl` `.tmpl.md` template into a live inspection preview displaying
    /// the typed frontmatter schema card (`name`, `description`, `types`, `params`) and body with
    /// highlighted `{{ expr }}` and `{% ... %}` directives.
    ///
    /// # Errors
    /// Returns [`MdTmplRenderError`] if the template's YAML frontmatter or types are malformed.
    #[cfg(feature = "md-tmpl")]
    pub fn from_md_tmpl_preview(source: &str) -> Result<Self, MdTmplRenderError> {
        let (header, body) = parse_md_tmpl_header(source)?;
        let raw_fm = vut_core::split_frontmatter(source)
            .0
            .unwrap_or("")
            .trim()
            .to_owned();
        let blocks = parse_markdown_template_body(body);
        let doc = MarkdownDocument {
            frontmatter: Some(MarkdownFrontmatter {
                raw: raw_fm,
                template: Some(header),
            }),
            blocks,
        };
        Ok(Self::from_document(doc))
    }

    /// Sets the accessible region label exposed to screen readers.
    #[must_use]
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    /// Shows or hides the YAML / `md-tmpl` frontmatter header card above the rendered body.
    #[must_use]
    pub const fn show_frontmatter(mut self, show: bool) -> Self {
        self.show_frontmatter = show;
        self
    }

    /// Enables tighter vertical rhythm for tooltips, chat bubbles, and HUD codex drawers.
    #[must_use]
    pub const fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }
}

impl HasModifier for MarkdownView {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl Widget for MarkdownView {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let metrics = render::RenderMetrics::new(self.compact);
        let plain = self.document.plain_text();
        let mut cmd = parent.spawn((
            Node {
                flex_direction: FlexDirection::Column,
                width: Val::Percent(100.0),
                row_gap: Val::Px(metrics.block_gap),
                ..default()
            },
            MarkdownViewState {
                document: self.document.clone(),
                show_frontmatter: self.show_frontmatter,
                compact: self.compact,
            },
            A11yNode::new(vut_core::A11yRole::Group)
                .label(self.label)
                .value(plain),
            Pickable::IGNORE,
        ));
        self.modifier.apply(&mut cmd);
        let view = cmd.id();

        cmd.with_children(|col| {
            render::spawn_document(col, view, &self.document, self.show_frontmatter, metrics);
        });

        view
    }
}

/// Plugin registering interactive [`MarkdownLinkClicked`] and [`MarkdownCodeCopied`] messages.
#[derive(Debug, Default, Clone, Copy)]
pub struct VutMarkdownPlugin;

impl Plugin for VutMarkdownPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<MarkdownLinkClicked>()
            .add_message::<MarkdownCodeCopied>();
    }
}
