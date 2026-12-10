//! Theme-tokenized Bevy UI renderer for [`vut_core::MarkdownDocument`].
//!
//! Maps Markdown blocks, inline rich typography (`TextSpan`), GitHub alert callouts, GFM pipe
//! tables, task lists, copyable code blocks, interactive links, and `md-tmpl` typed frontmatter
//! schema headers cleanly onto VUT's 3-tier theme & `AccessKit` accessibility pipeline.

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use bevy_picking::prelude::PointerClick;
use vut_core::{
    A11yRole, IconGlyph, MIN_TOUCH_TARGET_PX, MarkdownAlertKind, MarkdownAlign, MarkdownBlock,
    MarkdownDocument, MarkdownHeadingLevel, MarkdownInline, MarkdownListItem, MdTmplHeader,
    TextRole, inlines_plain_text,
};

use super::{MarkdownCodeCopied, MarkdownLinkClicked};
use crate::{
    Button, Interaction,
    accessibility::A11yNode,
    focus::{FocusActivate, next_auto_tab_index},
    surfaces::VutIconSurface,
    theme::{BorderRole, InkRole, RadiusRole, SurfaceRole, ThemedStyle},
    touch::TouchTargetMinimum,
    widgets::text_input::VutClipboard,
};

#[derive(Component, Debug, Clone)]
pub(super) struct MarkdownLinkAction {
    pub view: Entity,
    pub destination: String,
    pub label: String,
}

#[derive(Component, Debug, Clone)]
pub(super) struct MarkdownCopyCodeAction {
    pub view: Entity,
    pub language: Option<String>,
    pub code: String,
}

#[derive(Clone, Copy)]
pub(super) struct RenderMetrics {
    pub block_gap: f32,
    pub list_gap: f32,
    pub code_pad: f32,
    pub cell_pad_x: f32,
    pub cell_pad_y: f32,
}

impl RenderMetrics {
    pub(super) const fn new(compact: bool) -> Self {
        if compact {
            Self {
                block_gap: 6.0,
                list_gap: 4.0,
                code_pad: 8.0,
                cell_pad_x: 8.0,
                cell_pad_y: 5.0,
            }
        } else {
            Self {
                block_gap: 10.0,
                list_gap: 6.0,
                code_pad: 12.0,
                cell_pad_x: 10.0,
                cell_pad_y: 7.0,
            }
        }
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_link_click(
    trigger: On<'_, '_, PointerClick>,
    arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
    links: Query<'_, '_, &MarkdownLinkAction>,
    mut out: MessageWriter<'_, MarkdownLinkClicked>,
) {
    if crate::touch::should_suppress_touch_click(
        trigger.pointer.id,
        trigger.entity,
        arena.as_deref(),
    ) {
        return;
    }
    if let Ok(link) = links.get(trigger.entity) {
        out.write(MarkdownLinkClicked {
            view: link.view,
            destination: link.destination.clone(),
            label: link.label.clone(),
        });
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_link_activate(
    trigger: On<'_, '_, FocusActivate>,
    links: Query<'_, '_, &MarkdownLinkAction>,
    mut out: MessageWriter<'_, MarkdownLinkClicked>,
) {
    if let Ok(link) = links.get(trigger.target) {
        out.write(MarkdownLinkClicked {
            view: link.view,
            destination: link.destination.clone(),
            label: link.label.clone(),
        });
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_copy_code_click(
    trigger: On<'_, '_, PointerClick>,
    arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
    actions: Query<'_, '_, &MarkdownCopyCodeAction>,
    mut clipboard: Option<ResMut<'_, VutClipboard>>,
    mut out: MessageWriter<'_, MarkdownCodeCopied>,
) {
    if crate::touch::should_suppress_touch_click(
        trigger.pointer.id,
        trigger.entity,
        arena.as_deref(),
    ) {
        return;
    }
    if let Ok(act) = actions.get(trigger.entity) {
        if let Some(ref mut cb) = clipboard {
            cb.set_text(act.code.clone());
        }
        out.write(MarkdownCodeCopied {
            view: act.view,
            language: act.language.clone(),
            code: act.code.clone(),
        });
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_copy_code_activate(
    trigger: On<'_, '_, FocusActivate>,
    actions: Query<'_, '_, &MarkdownCopyCodeAction>,
    mut clipboard: Option<ResMut<'_, VutClipboard>>,
    mut out: MessageWriter<'_, MarkdownCodeCopied>,
) {
    if let Ok(act) = actions.get(trigger.target) {
        if let Some(ref mut cb) = clipboard {
            cb.set_text(act.code.clone());
        }
        out.write(MarkdownCodeCopied {
            view: act.view,
            language: act.language.clone(),
            code: act.code.clone(),
        });
    }
}

pub(super) fn spawn_document(
    parent: &mut ChildSpawnerCommands<'_>,
    view: Entity,
    doc: &MarkdownDocument,
    show_frontmatter: bool,
    metrics: RenderMetrics,
) {
    if show_frontmatter && let Some(ref fm) = doc.frontmatter {
        if let Some(ref hdr) = fm.template {
            spawn_md_tmpl_header_card(parent, hdr, metrics);
        } else if !fm.raw.is_empty() {
            spawn_raw_frontmatter_card(parent, &fm.raw, metrics);
        }
    }

    for block in &doc.blocks {
        spawn_block(parent, view, block, metrics);
    }
}

fn spawn_md_tmpl_schema_chips(card: &mut ChildSpawnerCommands<'_>, hdr: &MdTmplHeader) {
    if hdr.types.is_empty() && hdr.params.is_empty() {
        return;
    }
    card.spawn(Node {
        flex_direction: FlexDirection::Row,
        flex_wrap: FlexWrap::Wrap,
        width: Val::Percent(100.0),
        column_gap: Val::Px(6.0),
        row_gap: Val::Px(6.0),
        ..default()
    })
    .with_children(|chips| {
        for ty in &hdr.types {
            spawn_schema_chip(
                chips,
                format!("type {} = {}", ty.name, ty.definition),
                SurfaceRole::ContainerHigh,
                InkRole::OnSurface,
            );
        }
        for param in &hdr.params {
            let suffix = if param.has_sanitize_policy {
                " | sanitize"
            } else if param.has_default {
                " (default)"
            } else {
                ""
            };
            spawn_schema_chip(
                chips,
                format!("{}: {}{}", param.name, param.type_expr, suffix),
                SurfaceRole::PrimarySoft,
                InkRole::Accent,
            );
        }
    });
}

fn spawn_md_tmpl_header_card(
    parent: &mut ChildSpawnerCommands<'_>,
    hdr: &MdTmplHeader,
    metrics: RenderMetrics,
) {
    let title = hdr.name.as_deref().unwrap_or("md-tmpl template");
    parent
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                width: Val::Percent(100.0),
                padding: UiRect::all(Val::Px(metrics.code_pad)),
                row_gap: Val::Px(8.0),
                ..default()
            },
            ThemedStyle {
                surface: Some(SurfaceRole::Container),
                border: Some(BorderRole::OutlineSubtle),
                radius: Some(RadiusRole::Md),
                ..default()
            },
            A11yNode::new(A11yRole::Group).label(format!("Template schema: {title}")),
            Pickable::IGNORE,
        ))
        .with_children(|card| {
            card.spawn(Node {
                flex_direction: FlexDirection::Row,
                width: Val::Percent(100.0),
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                column_gap: Val::Px(8.0),
                ..default()
            })
            .with_children(|top| {
                top.spawn((
                    Text::new(title.to_owned()),
                    ThemedStyle::text(TextRole::Label, InkRole::OnSurface),
                    Pickable::IGNORE,
                ));
                let status_label = if hdr.rendered {
                    "md-tmpl · Rendered"
                } else {
                    "md-tmpl · Schema Preview"
                };
                top.spawn((
                    Node {
                        padding: UiRect::axes(Val::Px(8.0), Val::Px(3.0)),
                        ..default()
                    },
                    ThemedStyle {
                        surface: Some(if hdr.rendered {
                            SurfaceRole::PrimarySoft
                        } else {
                            SurfaceRole::ContainerHigh
                        }),
                        radius: Some(RadiusRole::Full),
                        force_borderless: true,
                        ..default()
                    },
                    Pickable::IGNORE,
                ))
                .with_children(|pill| {
                    pill.spawn((
                        Text::new(status_label),
                        ThemedStyle::text(TextRole::Caption, InkRole::Accent),
                        Pickable::IGNORE,
                    ));
                });
            });

            if let Some(ref desc) = hdr.description {
                card.spawn((
                    Text::new(desc.clone()),
                    ThemedStyle::text(TextRole::BodySm, InkRole::OnSurfaceMuted),
                    Pickable::IGNORE,
                ));
            }
            spawn_md_tmpl_schema_chips(card, hdr);
        });
}

fn spawn_schema_chip(
    parent: &mut ChildSpawnerCommands<'_>,
    text: String,
    surface: SurfaceRole,
    ink: InkRole,
) {
    parent
        .spawn((
            Node {
                padding: UiRect::axes(Val::Px(8.0), Val::Px(3.0)),
                ..default()
            },
            ThemedStyle {
                surface: Some(surface),
                radius: Some(RadiusRole::Sm),
                force_borderless: true,
                ..default()
            },
            Pickable::IGNORE,
        ))
        .with_children(|chip| {
            chip.spawn((
                Text::new(text),
                ThemedStyle::text(TextRole::Code, ink),
                Pickable::IGNORE,
            ));
        });
}

fn spawn_raw_frontmatter_card(
    parent: &mut ChildSpawnerCommands<'_>,
    raw: &str,
    metrics: RenderMetrics,
) {
    parent
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                width: Val::Percent(100.0),
                padding: UiRect::all(Val::Px(metrics.code_pad)),
                row_gap: Val::Px(4.0),
                ..default()
            },
            ThemedStyle {
                surface: Some(SurfaceRole::ContainerLow),
                border: Some(BorderRole::OutlineSubtle),
                radius: Some(RadiusRole::Md),
                ..default()
            },
            Pickable::IGNORE,
        ))
        .with_children(|card| {
            card.spawn((
                Text::new("Frontmatter"),
                ThemedStyle::text(TextRole::Caption, InkRole::OnSurfaceMuted),
                Pickable::IGNORE,
            ));
            card.spawn((
                Text::new(raw.to_owned()),
                ThemedStyle::text(TextRole::Code, InkRole::OnSurface),
                Pickable::IGNORE,
            ));
        });
}

fn spawn_block(
    parent: &mut ChildSpawnerCommands<'_>,
    view: Entity,
    block: &MarkdownBlock,
    metrics: RenderMetrics,
) {
    match block {
        MarkdownBlock::Heading { level, content } => {
            spawn_heading(parent, view, *level, content);
        }
        MarkdownBlock::Paragraph(inlines) => {
            spawn_rich_paragraph(parent, view, inlines, TextRole::Body, InkRole::OnSurface);
        }
        MarkdownBlock::CodeBlock { language, code } => {
            spawn_code_block(parent, view, language.as_deref(), code, metrics);
        }
        MarkdownBlock::BlockQuote { alert, blocks } => {
            spawn_blockquote(parent, view, *alert, blocks, metrics);
        }
        MarkdownBlock::List {
            ordered_start,
            items,
        } => {
            spawn_list(parent, view, *ordered_start, items, metrics);
        }
        MarkdownBlock::Table {
            headers,
            alignments,
            rows,
        } => {
            spawn_table(parent, view, headers, alignments, rows, metrics);
        }
        MarkdownBlock::ThematicBreak => {
            parent.spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(1.0),
                    margin: UiRect::vertical(Val::Px(4.0)),
                    ..default()
                },
                ThemedStyle {
                    surface: Some(SurfaceRole::ContainerHigh),
                    force_borderless: true,
                    ..default()
                },
                Pickable::IGNORE,
            ));
        }
    }
}

fn spawn_heading(
    parent: &mut ChildSpawnerCommands<'_>,
    view: Entity,
    level: MarkdownHeadingLevel,
    content: &[MarkdownInline],
) {
    let text_role = match level {
        MarkdownHeadingLevel::H1 => TextRole::Headline,
        MarkdownHeadingLevel::H2 => TextRole::Title,
        MarkdownHeadingLevel::H3 => TextRole::Subtitle,
        MarkdownHeadingLevel::H4 | MarkdownHeadingLevel::H5 | MarkdownHeadingLevel::H6 => {
            TextRole::Label
        }
    };
    let plain = inlines_plain_text(content);
    let mut col = parent.spawn((
        Node {
            flex_direction: FlexDirection::Column,
            width: Val::Percent(100.0),
            row_gap: Val::Px(4.0),
            margin: UiRect::top(Val::Px(if matches!(level, MarkdownHeadingLevel::H1) {
                2.0
            } else {
                6.0
            })),
            ..default()
        },
        A11yNode::new(A11yRole::Heading).label(plain),
        Pickable::IGNORE,
    ));
    col.with_children(|hdr| {
        spawn_rich_paragraph(hdr, view, content, text_role, InkRole::OnSurface);
        if matches!(level, MarkdownHeadingLevel::H1 | MarkdownHeadingLevel::H2) {
            hdr.spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(1.0),
                    ..default()
                },
                ThemedStyle {
                    surface: Some(SurfaceRole::ContainerHigh),
                    force_borderless: true,
                    ..default()
                },
                Pickable::IGNORE,
            ));
        }
    });
}

fn collect_links<'a>(inlines: &'a [MarkdownInline], out: &mut Vec<(String, &'a str)>) {
    for span in inlines {
        match span {
            MarkdownInline::Link {
                label, destination, ..
            } => out.push((inlines_plain_text(label), destination.as_str())),
            MarkdownInline::Strong(inner)
            | MarkdownInline::Emphasis(inner)
            | MarkdownInline::Strikethrough(inner) => collect_links(inner, out),
            _ => {}
        }
    }
}

fn spawn_text_spans(
    text_root: &mut ChildSpawnerCommands<'_>,
    inlines: &[MarkdownInline],
    base_role: TextRole,
    base_ink: InkRole,
) {
    for span in inlines {
        match span {
            MarkdownInline::Text(s) => {
                text_root.spawn((
                    TextSpan::new(s.clone()),
                    ThemedStyle::text(base_role, base_ink),
                ));
            }
            MarkdownInline::Strong(inner) => {
                let role = if matches!(base_role, TextRole::Body | TextRole::BodySm) {
                    TextRole::Label
                } else {
                    base_role
                };
                spawn_text_spans(text_root, inner, role, InkRole::OnSurface);
            }
            MarkdownInline::Emphasis(inner) => {
                spawn_text_spans(text_root, inner, base_role, InkRole::OnSurfaceMuted);
            }
            MarkdownInline::Strikethrough(inner) => {
                let plain = inlines_plain_text(inner);
                text_root.spawn((
                    TextSpan::new(plain),
                    ThemedStyle::text(base_role, InkRole::OnSurfaceSubtle),
                ));
            }
            MarkdownInline::Code(code) => {
                text_root.spawn((
                    TextSpan::new(code.clone()),
                    ThemedStyle::text(TextRole::Code, InkRole::Accent),
                ));
            }
            MarkdownInline::Link { label, .. } => {
                let text = inlines_plain_text(label);
                text_root.spawn((
                    TextSpan::new(text),
                    ThemedStyle::text(TextRole::Label, InkRole::Accent),
                ));
            }
            MarkdownInline::TemplateTag(tag) => {
                text_root.spawn((
                    TextSpan::new(tag.clone()),
                    ThemedStyle::text(TextRole::Code, InkRole::Accent),
                ));
            }
            MarkdownInline::SoftBreak => {
                text_root.spawn((TextSpan::new(" "), ThemedStyle::text(base_role, base_ink)));
            }
            MarkdownInline::HardBreak => {
                text_root.spawn((TextSpan::new("\n"), ThemedStyle::text(base_role, base_ink)));
            }
        }
    }
}

fn spawn_rich_paragraph(
    parent: &mut ChildSpawnerCommands<'_>,
    view: Entity,
    inlines: &[MarkdownInline],
    base_role: TextRole,
    base_ink: InkRole,
) {
    spawn_rich_paragraph_aligned(
        parent,
        view,
        inlines,
        base_role,
        base_ink,
        MarkdownAlign::None,
    );
}

const fn text_justify_for_align(align: MarkdownAlign) -> Justify {
    match align {
        MarkdownAlign::None | MarkdownAlign::Left => Justify::Left,
        MarkdownAlign::Center => Justify::Center,
        MarkdownAlign::Right => Justify::Right,
    }
}

fn resolve_single_inline_leaf(
    inlines: &[MarkdownInline],
    base_role: TextRole,
    base_ink: InkRole,
) -> Option<(&str, TextRole, InkRole)> {
    let [only] = inlines else {
        return None;
    };
    match only {
        MarkdownInline::Text(s) => Some((s.as_str(), base_role, base_ink)),
        MarkdownInline::Code(code) => Some((code.as_str(), TextRole::Code, InkRole::Accent)),
        MarkdownInline::TemplateTag(tag) => Some((tag.as_str(), TextRole::Code, InkRole::Accent)),
        MarkdownInline::Strong(inner) => {
            let role = if matches!(base_role, TextRole::Body | TextRole::BodySm) {
                TextRole::Label
            } else {
                base_role
            };
            resolve_single_inline_leaf(inner, role, InkRole::OnSurface)
        }
        MarkdownInline::Emphasis(inner) => {
            resolve_single_inline_leaf(inner, base_role, InkRole::OnSurfaceMuted)
        }
        _ => None,
    }
}

fn spawn_rich_paragraph_aligned(
    parent: &mut ChildSpawnerCommands<'_>,
    view: Entity,
    inlines: &[MarkdownInline],
    base_role: TextRole,
    base_ink: InkRole,
    align: MarkdownAlign,
) {
    if let Some((leaf_text, role, ink)) = resolve_single_inline_leaf(inlines, base_role, base_ink) {
        parent.spawn((
            Text::new(leaf_text),
            TextLayout::justify(text_justify_for_align(align)),
            ThemedStyle::text(role, ink),
            A11yNode::new(A11yRole::StaticText).label(leaf_text),
            Pickable::IGNORE,
        ));
        return;
    }

    let mut links = Vec::new();
    collect_links(inlines, &mut links);
    let plain = inlines_plain_text(inlines);

    parent
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                width: Val::Percent(100.0),
                row_gap: Val::Px(4.0),
                ..default()
            },
            Pickable::IGNORE,
        ))
        .with_children(|wrap| {
            wrap.spawn((
                Text::new(""),
                TextLayout::justify(text_justify_for_align(align)),
                ThemedStyle::text(base_role, base_ink),
                A11yNode::new(A11yRole::StaticText).label(plain),
                Pickable::IGNORE,
            ))
            .with_children(|root| {
                spawn_text_spans(root, inlines, base_role, base_ink);
            });

            if !links.is_empty() {
                spawn_link_chips(wrap, view, links);
            }
        });
}

fn spawn_link_chips(wrap: &mut ChildSpawnerCommands<'_>, view: Entity, links: Vec<(String, &str)>) {
    wrap.spawn(Node {
        flex_direction: FlexDirection::Row,
        flex_wrap: FlexWrap::Wrap,
        column_gap: Val::Px(6.0),
        row_gap: Val::Px(4.0),
        ..default()
    })
    .with_children(|row| {
        for (label, dest) in links {
            let shown = if label.is_empty() {
                dest.to_owned()
            } else {
                label
            };
            row.spawn((
                Button,
                Node {
                    padding: UiRect::axes(Val::Px(10.0), Val::Px(4.0)),
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(5.0),
                    ..default()
                },
                TouchTargetMinimum {
                    pointer_min: Vec2::new(28.0, 24.0),
                    touch_min: Vec2::splat(MIN_TOUCH_TARGET_PX),
                },
                Interaction::None,
                ThemedStyle {
                    surface: Some(SurfaceRole::ContainerHigh),
                    border: Some(BorderRole::OutlineSubtle),
                    radius: Some(RadiusRole::Full),
                    interactive_state_layer: true,
                    ..default()
                },
                MarkdownLinkAction {
                    view,
                    destination: dest.to_owned(),
                    label: shown.clone(),
                },
                A11yNode::new(A11yRole::Button)
                    .label(format!("Open link: {shown}"))
                    .value(dest.to_owned()),
                next_auto_tab_index(),
            ))
            .with_children(|btn| {
                btn.spawn((
                    Text::new(shown),
                    ThemedStyle::text(TextRole::Caption, InkRole::Accent),
                    Pickable::IGNORE,
                ));
                btn.spawn((
                    Node {
                        width: Val::Px(10.0),
                        height: Val::Px(10.0),
                        ..default()
                    },
                    VutIconSurface {
                        glyph: Some(IconGlyph::ChevronRight),
                        ink: InkRole::Accent,
                        color_override: None,
                        stroke: 0.14,
                        mirror_in_rtl: true,
                        opacity: 0.9,
                    },
                    Pickable::IGNORE,
                ));
            })
            .observe(on_link_click)
            .observe(on_link_activate);
        }
    });
}

fn spawn_code_block(
    parent: &mut ChildSpawnerCommands<'_>,
    view: Entity,
    language: Option<&str>,
    code: &str,
    metrics: RenderMetrics,
) {
    let lang_label = language.unwrap_or("text").to_owned();
    parent
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                width: Val::Percent(100.0),
                overflow: Overflow::clip(),
                ..default()
            },
            ThemedStyle {
                surface: Some(SurfaceRole::Sunken),
                border: Some(BorderRole::OutlineSubtle),
                radius: Some(RadiusRole::Md),
                ..default()
            },
            A11yNode::new(A11yRole::Group).label(format!("Code block ({lang_label})")),
            Pickable::IGNORE,
        ))
        .with_children(|box_col| {
            box_col
                .spawn((
                    Node {
                        flex_direction: FlexDirection::Row,
                        width: Val::Percent(100.0),
                        padding: UiRect::axes(Val::Px(metrics.code_pad), Val::Px(6.0)),
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    ThemedStyle {
                        surface: Some(SurfaceRole::Container),
                        force_borderless: true,
                        ..default()
                    },
                ))
                .with_children(|bar| {
                    bar.spawn((
                        Text::new(lang_label.clone()),
                        ThemedStyle::text(TextRole::Caption, InkRole::OnSurfaceMuted),
                        Pickable::IGNORE,
                    ));
                    bar.spawn((
                        Button,
                        Node {
                            padding: UiRect::axes(Val::Px(8.0), Val::Px(3.0)),
                            align_items: AlignItems::Center,
                            justify_content: JustifyContent::Center,
                            ..default()
                        },
                        TouchTargetMinimum {
                            pointer_min: Vec2::new(44.0, 22.0),
                            touch_min: Vec2::splat(MIN_TOUCH_TARGET_PX),
                        },
                        Interaction::None,
                        ThemedStyle {
                            surface: Some(SurfaceRole::ContainerHigh),
                            radius: Some(RadiusRole::Sm),
                            interactive_state_layer: true,
                            force_borderless: true,
                            ..default()
                        },
                        MarkdownCopyCodeAction {
                            view,
                            language: language.map(str::to_owned),
                            code: code.to_owned(),
                        },
                        A11yNode::new(A11yRole::Button)
                            .label(format!("Copy {lang_label} code snippet")),
                        next_auto_tab_index(),
                    ))
                    .with_children(|btn| {
                        btn.spawn((
                            Text::new("Copy"),
                            ThemedStyle::text(TextRole::Caption, InkRole::OnSurface),
                            Pickable::IGNORE,
                        ));
                    })
                    .observe(on_copy_code_click)
                    .observe(on_copy_code_activate);
                });

            box_col
                .spawn((
                    Node {
                        width: Val::Percent(100.0),
                        padding: UiRect::all(Val::Px(metrics.code_pad)),
                        ..default()
                    },
                    Pickable::IGNORE,
                ))
                .with_children(|body| {
                    body.spawn((
                        Text::new(code.to_owned()),
                        ThemedStyle::text(TextRole::Code, InkRole::OnSurface),
                        Pickable::IGNORE,
                    ));
                });
        });
}

const fn alert_accent_color(kind: MarkdownAlertKind) -> Color {
    match kind {
        MarkdownAlertKind::Note => Color::srgb(0.24, 0.68, 0.96),
        MarkdownAlertKind::Tip => Color::srgb(0.22, 0.80, 0.50),
        MarkdownAlertKind::Important => Color::srgb(0.68, 0.46, 0.98),
        MarkdownAlertKind::Warning => Color::srgb(0.95, 0.68, 0.20),
        MarkdownAlertKind::Caution => Color::srgb(0.94, 0.34, 0.36),
    }
}

fn spawn_blockquote(
    parent: &mut ChildSpawnerCommands<'_>,
    view: Entity,
    alert: Option<MarkdownAlertKind>,
    blocks: &[MarkdownBlock],
    metrics: RenderMetrics,
) {
    let accent = alert.map_or(Color::srgba(0.55, 0.65, 0.78, 0.55), alert_accent_color);
    parent
        .spawn((
            Node {
                flex_direction: FlexDirection::Row,
                width: Val::Percent(100.0),
                overflow: Overflow::clip(),
                ..default()
            },
            ThemedStyle {
                surface: Some(if alert.is_some() {
                    SurfaceRole::Container
                } else {
                    SurfaceRole::ContainerLow
                }),
                radius: Some(RadiusRole::Md),
                force_borderless: true,
                ..default()
            },
            A11yNode::new(A11yRole::Group).label(alert.map_or("Quote", MarkdownAlertKind::label)),
            Pickable::IGNORE,
        ))
        .with_children(|row| {
            row.spawn((
                Node {
                    width: Val::Px(4.0),
                    flex_shrink: 0.0,
                    ..default()
                },
                BackgroundColor(accent),
                Pickable::IGNORE,
            ));

            row.spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    flex_grow: 1.0,
                    padding: UiRect::all(Val::Px(metrics.code_pad)),
                    row_gap: Val::Px(6.0),
                    ..default()
                },
                Pickable::IGNORE,
            ))
            .with_children(|inner| {
                if let Some(kind) = alert {
                    inner.spawn((
                        Text::new(kind.label()),
                        ThemedStyle::text(TextRole::Label, InkRole::OnSurface),
                        TextColor(accent),
                        Pickable::IGNORE,
                    ));
                }
                for child in blocks {
                    spawn_block(inner, view, child, metrics);
                }
            });
        });
}

fn spawn_list(
    parent: &mut ChildSpawnerCommands<'_>,
    view: Entity,
    ordered_start: Option<u64>,
    items: &[MarkdownListItem],
    metrics: RenderMetrics,
) {
    parent
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                width: Val::Percent(100.0),
                row_gap: Val::Px(metrics.list_gap),
                padding: UiRect::left(Val::Px(4.0)),
                ..default()
            },
            A11yNode::new(A11yRole::List),
            Pickable::IGNORE,
        ))
        .with_children(|list| {
            for (idx, item) in items.iter().enumerate() {
                list.spawn((
                    Node {
                        flex_direction: FlexDirection::Row,
                        width: Val::Percent(100.0),
                        align_items: AlignItems::FlexStart,
                        column_gap: Val::Px(8.0),
                        ..default()
                    },
                    A11yNode::new(A11yRole::ListItem),
                    Pickable::IGNORE,
                ))
                .with_children(|row| {
                    spawn_list_marker(row, ordered_start, idx, item.checked);
                    row.spawn((
                        Node {
                            flex_direction: FlexDirection::Column,
                            flex_grow: 1.0,
                            row_gap: Val::Px(4.0),
                            ..default()
                        },
                        Pickable::IGNORE,
                    ))
                    .with_children(|body| {
                        for b in &item.blocks {
                            spawn_block(body, view, b, metrics);
                        }
                    });
                });
            }
        });
}

fn spawn_list_marker(
    row: &mut ChildSpawnerCommands<'_>,
    ordered_start: Option<u64>,
    idx: usize,
    checked: Option<bool>,
) {
    if let Some(is_checked) = checked {
        row.spawn((
            Node {
                width: Val::Px(16.0),
                height: Val::Px(16.0),
                margin: UiRect::top(Val::Px(2.0)),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                flex_shrink: 0.0,
                ..default()
            },
            ThemedStyle {
                surface: Some(if is_checked {
                    SurfaceRole::Primary
                } else {
                    SurfaceRole::Sunken
                }),
                border: Some(if is_checked {
                    BorderRole::Primary
                } else {
                    BorderRole::Outline
                }),
                radius: Some(RadiusRole::Sm),
                ..default()
            },
            Pickable::IGNORE,
        ))
        .with_children(|box_node| {
            if is_checked {
                box_node.spawn((
                    Node {
                        width: Val::Px(11.0),
                        height: Val::Px(11.0),
                        ..default()
                    },
                    VutIconSurface {
                        glyph: Some(IconGlyph::Check),
                        ink: InkRole::OnPrimary,
                        color_override: None,
                        stroke: 0.16,
                        mirror_in_rtl: false,
                        opacity: 1.0,
                    },
                    Pickable::IGNORE,
                ));
            }
        });
    } else if let Some(start) = ordered_start {
        let offset = u64::try_from(idx).unwrap_or_else(|err| {
            tracing::warn!("markdown ordered list index overflowed u64: {err}");
            u64::MAX
        });
        let num = start.saturating_add(offset);
        row.spawn((
            Node {
                min_width: Val::Px(18.0),
                flex_shrink: 0.0,
                ..default()
            },
            Text::new(format!("{num}.")),
            ThemedStyle::text(TextRole::Numeric, InkRole::Accent),
            Pickable::IGNORE,
        ));
    } else {
        row.spawn((
            Node {
                width: Val::Px(6.0),
                height: Val::Px(6.0),
                margin: UiRect::new(Val::Px(4.0), Val::Px(4.0), Val::Px(7.0), Val::Px(0.0)),
                flex_shrink: 0.0,
                ..default()
            },
            ThemedStyle {
                surface: Some(SurfaceRole::Primary),
                radius: Some(RadiusRole::Full),
                force_borderless: true,
                ..default()
            },
            Pickable::IGNORE,
        ));
    }
}

const fn table_justify(align: MarkdownAlign) -> JustifyContent {
    match align {
        MarkdownAlign::None | MarkdownAlign::Left => JustifyContent::FlexStart,
        MarkdownAlign::Center => JustifyContent::Center,
        MarkdownAlign::Right => JustifyContent::FlexEnd,
    }
}

fn spawn_table_row(
    tbl: &mut ChildSpawnerCommands<'_>,
    view: Entity,
    cells: &[Vec<MarkdownInline>],
    alignments: &[MarkdownAlign],
    surface: SurfaceRole,
    text_role: TextRole,
    metrics: RenderMetrics,
) {
    tbl.spawn((
        Node {
            flex_direction: FlexDirection::Row,
            width: Val::Percent(100.0),
            ..default()
        },
        ThemedStyle {
            surface: Some(surface),
            force_borderless: true,
            ..default()
        },
        A11yNode::new(A11yRole::Row),
        Pickable::IGNORE,
    ))
    .with_children(|r| {
        for (col_idx, cell) in cells.iter().enumerate() {
            let align = alignments
                .get(col_idx)
                .copied()
                .unwrap_or(MarkdownAlign::None);
            if let Some((text, role, ink)) =
                resolve_single_inline_leaf(cell, text_role, InkRole::OnSurface)
            {
                r.spawn((
                    Node {
                        flex_grow: 1.0,
                        flex_basis: Val::Px(0.0),
                        padding: UiRect::axes(
                            Val::Px(metrics.cell_pad_x),
                            Val::Px(metrics.cell_pad_y),
                        ),
                        ..default()
                    },
                    Text::new(text.to_owned()),
                    TextLayout::justify(text_justify_for_align(align)),
                    ThemedStyle::text(role, ink),
                    A11yNode::new(A11yRole::Cell).label(text.to_owned()),
                    Pickable::IGNORE,
                ));
            } else {
                r.spawn((
                    Node {
                        flex_grow: 1.0,
                        flex_basis: Val::Px(0.0),
                        padding: UiRect::axes(
                            Val::Px(metrics.cell_pad_x),
                            Val::Px(metrics.cell_pad_y),
                        ),
                        justify_content: table_justify(align),
                        ..default()
                    },
                    A11yNode::new(A11yRole::Cell).label(inlines_plain_text(cell)),
                    Pickable::IGNORE,
                ))
                .with_children(|c| {
                    spawn_rich_paragraph_aligned(
                        c,
                        view,
                        cell,
                        text_role,
                        InkRole::OnSurface,
                        align,
                    );
                });
            }
        }
    });
}

fn spawn_table(
    parent: &mut ChildSpawnerCommands<'_>,
    view: Entity,
    headers: &[Vec<MarkdownInline>],
    alignments: &[MarkdownAlign],
    rows: &[Vec<Vec<MarkdownInline>>],
    metrics: RenderMetrics,
) {
    parent
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                width: Val::Percent(100.0),
                overflow: Overflow::clip(),
                ..default()
            },
            ThemedStyle {
                surface: Some(SurfaceRole::ContainerLow),
                border: Some(BorderRole::OutlineSubtle),
                radius: Some(RadiusRole::Md),
                ..default()
            },
            A11yNode::new(A11yRole::Table).label("Markdown table"),
            Pickable::IGNORE,
        ))
        .with_children(|tbl| {
            if !headers.is_empty() {
                spawn_table_row(
                    tbl,
                    view,
                    headers,
                    alignments,
                    SurfaceRole::ContainerHigh,
                    TextRole::Label,
                    metrics,
                );
            }
            for (row_idx, row) in rows.iter().enumerate() {
                let surface = if row_idx % 2 == 1 {
                    SurfaceRole::Container
                } else {
                    SurfaceRole::ContainerLow
                };
                spawn_table_row(
                    tbl,
                    view,
                    row,
                    alignments,
                    surface,
                    TextRole::BodySm,
                    metrics,
                );
            }
        });
}
