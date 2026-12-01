use bevy::prelude::*;
use vut::{Button, Interaction};

use super::{
    global_menu::spawn_global_menu,
    state::{
        ContextMenu, ContextMenuAction, ContextMenuBackdrop, ContextMenuDialog, ContextMenuItem,
        MenuContext,
    },
};
use crate::{
    core::module::ModuleRegistry,
    ui::{theme::Theme, widgets::scroll_container::ScrollContainer},
};

/// Global Z-index for the full-screen context menu backdrop
/// (above `Minimap` 95, `FileBrowser` 100, `VirtualKeyboard` 120/130, `TopPanel` 200; below Modals 300..=320).
pub const CONTEXT_MENU_BACKDROP_Z: i32 = 260;
/// Global Z-index for the context menu dialog container above [`CONTEXT_MENU_BACKDROP_Z`].
pub const CONTEXT_MENU_DIALOG_Z: i32 = 270;
/// Alias for [`CONTEXT_MENU_BACKDROP_Z`] (strictly above `VirtualKeyboardRoot` / `KeyboardToggleButton` / `TopPanel`).
pub const CONTEXT_MENU_BACKDROP_Z_INDEX: i32 = CONTEXT_MENU_BACKDROP_Z;
/// Alias for [`CONTEXT_MENU_DIALOG_Z`] (strictly above `ContextMenuBackdrop` and `VirtualKeyboardRoot`).
pub const CONTEXT_MENU_DIALOG_Z_INDEX: i32 = CONTEXT_MENU_DIALOG_Z;

pub(super) const MIN_MENU_UI_SCALE: f32 = 0.01;
const WINDOW_CLAMP_MARGIN_PX: f32 = 10.0;
const POPUP_PADDING_PX: f32 = 4.0;
const POPUP_BORDER_PX: f32 = 1.5;
const POPUP_RADIUS_PX: f32 = 6.0;
const NODE_MENU_WIDTH_PX: f32 = 350.0;
const NODE_MENU_HEIGHT_PX: f32 = 276.0;
const COMPACT_MENU_WIDTH_PX: f32 = 200.0;
const COMPACT_MENU_HEIGHT_PX: f32 = 68.0;
const WIRE_MENU_WIDTH_PX: f32 = 150.0;
const NODE_DESC_MAX_HEIGHT_PX: f32 = 200.0;
const NODE_DESC_FONT_SCALE: f32 = 0.85;
const POPUP_FONT_SIZE_TITLE: f32 = 16.0;
const MENU_FONT_SIZE_BODY: f32 = 14.0;
const MENU_BUTTON_HEIGHT: f32 = 28.0;
const MAX_DESC_CHARS: usize = 88;
const TRUNCATE_DESC_CHARS: usize = 85;
const MIN_WORD_BOUNDARY_CHARS: usize = 40;
const MIN_TRIM_DESC_CHARS: usize = 24;
const MIN_UNCLOSED_GROUP_CHARS: usize = 20;

const POPUP_BACKDROP_BG: Color = Color::srgba(0.0, 0.0, 0.0, 0.01);
pub(super) const DIALOG_SURFACE_BG: Color = Theme::CHASSIS_ALUMINUM;
pub(super) const DIALOG_HAIRLINE: Color = Theme::CHASSIS_BORDER;
pub(super) const MODULE_CARD_BG_REST: Color = Color::srgb(0.895, 0.898, 0.882);
pub(super) const MODULE_CARD_BG_HOVER: Color = Color::WHITE;
pub(super) const ACTION_BTN_BG_REST: Color = Theme::CHASSIS_KEYCAP;
pub(super) const ACTION_BTN_BG_HOVER: Color = Theme::CHASSIS_KEYCAP_HOVER;
pub(super) const DESTRUCTIVE_BTN_BG_REST: Color = Theme::ACCENT_ERROR;
pub(super) const DESTRUCTIVE_BTN_BG_HOVER: Color = Color::srgb(0.78, 0.12, 0.12);
pub(super) const CLOSE_BTN_BG_REST: Color = Color::NONE;
pub(super) const CLOSE_BTN_BG_HOVER: Color = Theme::CHASSIS_KEYCAP_HOVER;

#[derive(Debug)]
pub struct ContextMenuResources<'a> {
    pub registry: &'a ModuleRegistry,
    pub font: &'a Handle<Font>,
    pub asset_server: &'a AssetServer,
    pub ui_scale: f32,
    pub expanded_size: bool,
}

/// Extracts a concise single-line plain-text summary from a module's markdown documentation.
#[must_use]
pub fn extract_short_description(md: &str) -> String {
    let resolved = if let Some(stripped) = md
        .trim()
        .strip_prefix("docs/modules/")
        .and_then(|s| s.strip_suffix(".md"))
    {
        crate::resolve_embedded_module_doc("", stripped)
    } else {
        ""
    };
    let source = if resolved.is_empty() { md } else { resolved };
    let mut paragraph = String::new();
    for line in source.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if !paragraph.is_empty() {
                break;
            }
            continue;
        }
        if trimmed.starts_with('#')
            || trimmed.starts_with("```")
            || trimmed.starts_with('|')
            || trimmed.starts_with("- ")
        {
            if !paragraph.is_empty() {
                break;
            }
            continue;
        }
        if !paragraph.is_empty() {
            paragraph.push(' ');
        }
        paragraph.push_str(trimmed);
        if paragraph.len() > MAX_DESC_CHARS * 2 {
            break;
        }
    }
    if !paragraph.is_empty() {
        let mut output = String::with_capacity(paragraph.len());
        let mut chars = paragraph.chars().peekable();

        while let Some(c) = chars.next() {
            if c == '[' {
                let mut text_acc = String::new();
                let mut closed_bracket = false;

                for nc in chars.by_ref() {
                    if nc == ']' {
                        closed_bracket = true;
                        break;
                    }
                    text_acc.push(nc);
                }

                if closed_bracket && chars.next_if_eq(&'(').is_some() {
                    for uc in chars.by_ref() {
                        if uc == ')' {
                            break;
                        }
                    }
                    output.push_str(&text_acc);
                } else {
                    output.push('[');
                    output.push_str(&text_acc);
                    if closed_bracket {
                        output.push(']');
                    }
                }
            } else if c != '*' && c != '`' {
                output.push(c);
            }
        }
        if output.chars().count() > MAX_DESC_CHARS {
            return truncate_description_cleanly(&output);
        }
        if let Some(open_idx) = find_last_unclosed_group_byte(&output)
            && open_idx > MIN_UNCLOSED_GROUP_CHARS
        {
            let mut cleaned = output[..open_idx].to_string();
            trim_trailing_punct_and_space(&mut cleaned);
            cleaned.push_str("...");
            return cleaned;
        }
        return output;
    }
    "No description available.".to_string()
}

const fn is_dangling_trailing_punct(c: char) -> bool {
    matches!(
        c,
        ',' | ';' | ':' | '(' | '[' | '-' | '\u{2013}' | '\u{2014}' | '/' | '&' | '+' | '.'
    )
}

fn is_dangling_trailing_word(word: &str) -> bool {
    let core = word.trim_start_matches(['(', '[']);
    let lower = core.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "a" | "an"
            | "the"
            | "and"
            | "or"
            | "nor"
            | "but"
            | "of"
            | "to"
            | "for"
            | "in"
            | "on"
            | "at"
            | "by"
            | "from"
            | "with"
            | "without"
            | "into"
            | "onto"
            | "as"
            | "via"
            | "per"
            | "that"
            | "which"
            | "whose"
            | "is"
            | "are"
            | "be"
            | "its"
            | "their"
            | "your"
            | "such"
            | "between"
            | "through"
            | "across"
            | "over"
            | "under"
            | "within"
            | "whether"
            | "based"
            | "using"
            | "including"
            | "featuring"
            | "allows"
            | "instead"
    )
}

fn find_last_unclosed_group_byte(text: &str) -> Option<usize> {
    let mut stack: Vec<(char, usize)> = Vec::new();
    for (idx, ch) in text.char_indices() {
        match ch {
            '(' | '[' => stack.push((ch, idx)),
            ')' if stack.last().is_some_and(|&(open, _)| open == '(') => {
                stack.pop();
            }
            ']' if stack.last().is_some_and(|&(open, _)| open == '[') => {
                stack.pop();
            }
            _ => {}
        }
    }
    stack.last().map(|&(_, idx)| idx)
}

fn trim_trailing_punct_and_space(text: &mut String) {
    let trimmed_len = text
        .trim_end_matches(|c: char| c.is_whitespace() || is_dangling_trailing_punct(c))
        .len();
    if trimmed_len > 0 && trimmed_len < text.len() {
        text.truncate(trimmed_len);
    }
}

fn truncate_description_cleanly(output: &str) -> String {
    let mut truncated: String = output.chars().take(TRUNCATE_DESC_CHARS).collect();
    if let Some(last_space) = truncated.rfind(' ')
        && last_space > MIN_WORD_BOUNDARY_CHARS
    {
        truncated.truncate(last_space);
    }
    if let Some(open_idx) = find_last_unclosed_group_byte(&truncated)
        && open_idx > MIN_UNCLOSED_GROUP_CHARS
    {
        truncated.truncate(open_idx);
    }
    loop {
        let prev_len = truncated.len();
        trim_trailing_punct_and_space(&mut truncated);
        if let Some(sp) = truncated.rfind(' ')
            && sp > MIN_TRIM_DESC_CHARS
            && is_dangling_trailing_word(&truncated[sp + 1..])
        {
            truncated.truncate(sp);
        }
        if truncated.len() == prev_len {
            break;
        }
    }
    if let Some(open_idx) = find_last_unclosed_group_byte(&truncated)
        && open_idx > MIN_UNCLOSED_GROUP_CHARS
    {
        truncated.truncate(open_idx);
    }
    trim_trailing_punct_and_space(&mut truncated);
    truncated.push_str("...");
    truncated
}

fn alnum_lowercase(input: &str) -> String {
    input
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// Returns sorted module keys matching `search_query` (case-insensitive and alphanumeric-normalized
/// across both canonical and display names).
#[must_use]
pub(super) fn matching_sorted_modules<'a>(
    registry: &'a ModuleRegistry,
    search_query: &str,
) -> Vec<&'a str> {
    let query_lower = search_query.trim().to_ascii_lowercase();
    let query_alnum = alnum_lowercase(&query_lower);
    let mut items: Vec<&'a str> = registry
        .modules
        .keys()
        .map(String::as_str)
        .filter(|name| {
            if query_lower.is_empty() {
                return true;
            }
            let display = crate::ui::widgets::node::format_module_display_name(name);
            name.to_ascii_lowercase().contains(&query_lower)
                || display.to_ascii_lowercase().contains(&query_lower)
                || (!query_alnum.is_empty()
                    && (alnum_lowercase(name).contains(&query_alnum)
                        || alnum_lowercase(&display).contains(&query_alnum)))
        })
        .collect();
    items.sort_unstable_by(|a, b| {
        if query_lower.is_empty() {
            return a.cmp(b);
        }
        let rank = |name: &str| -> u8 {
            let lower = name.to_ascii_lowercase();
            let disp =
                crate::ui::widgets::node::format_module_display_name(name).to_ascii_lowercase();
            if lower == query_lower || disp == query_lower {
                0
            } else if lower.starts_with(&query_lower) || disp.starts_with(&query_lower) {
                1
            } else {
                2
            }
        };
        rank(a).cmp(&rank(b)).then_with(|| a.cmp(b))
    });
    items
}

struct SpawnContext<'a, 'w, 's> {
    commands: &'a mut Commands<'w, 's>,
    position: Vec2,
    resources: &'a ContextMenuResources<'a>,
    overlay_cam: Entity,
    window_size: Option<(f32, f32)>,
}

#[must_use]
const fn scale_val_px(val: Val, scale: f32) -> Val {
    match val {
        Val::Px(v) => Val::Px(v * scale),
        other => other,
    }
}

#[must_use]
const fn scale_ui_rect(rect: UiRect, scale: f32) -> UiRect {
    UiRect {
        left: scale_val_px(rect.left, scale),
        right: scale_val_px(rect.right, scale),
        top: scale_val_px(rect.top, scale),
        bottom: scale_val_px(rect.bottom, scale),
    }
}

impl SpawnContext<'_, '_, '_> {
    #[must_use]
    const fn inv_scale(&self) -> f32 {
        1.0 / self.resources.ui_scale.max(MIN_MENU_UI_SCALE)
    }

    fn clamp_position(&mut self, width: f32, height: f32) {
        if let Some((win_w, win_h)) = self.window_size {
            if self.position.x + width > win_w {
                self.position.x = (win_w - width - WINDOW_CLAMP_MARGIN_PX).max(0.0);
            }
            if self.position.x < 0.0 {
                self.position.x = WINDOW_CLAMP_MARGIN_PX;
            }
            if self.position.y + height > win_h {
                self.position.y = (win_h - height - WINDOW_CLAMP_MARGIN_PX).max(0.0);
            }
            if self.position.y < 0.0 {
                self.position.y = WINDOW_CLAMP_MARGIN_PX;
            }
        }
    }

    fn spawn_menu_with_backdrop(
        &mut self,
        width: f32,
        estimated_height: f32,
        build_menu: impl FnOnce(&mut ChildSpawnerCommands),
    ) {
        self.clamp_position(width, estimated_height);
        let inv_scale = self.inv_scale();
        let position = self.position;
        let overlay_cam = self.overlay_cam;

        self.commands
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    ..default()
                },
                Interaction::default(),
                bevy::ui::FocusPolicy::Block,
                ContextMenuBackdrop,
                ContextMenu,
                BackgroundColor(POPUP_BACKDROP_BG),
                GlobalZIndex(CONTEXT_MENU_BACKDROP_Z),
                UiTargetCamera(overlay_cam),
                bevy::camera::visibility::RenderLayers::layer(1),
            ))
            .with_children(|parent| {
                parent
                    .spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Px(position.x * inv_scale),
                            top: Val::Px(position.y * inv_scale),
                            width: Val::Px(width * inv_scale),
                            flex_direction: FlexDirection::Column,
                            padding: UiRect::all(Val::Px(POPUP_PADDING_PX * inv_scale)),
                            border: UiRect::all(Val::Px(POPUP_BORDER_PX * inv_scale)),
                            border_radius: BorderRadius::all(Val::Px(POPUP_RADIUS_PX * inv_scale)),
                            ..default()
                        },
                        Interaction::default(),
                        bevy::ui::FocusPolicy::Block,
                        ContextMenuDialog,
                        BackgroundColor(DIALOG_SURFACE_BG),
                        BorderColor::from(DIALOG_HAIRLINE),
                        GlobalZIndex(CONTEXT_MENU_DIALOG_Z),
                    ))
                    .with_children(build_menu);
            });
    }

    fn spawn_menu_button(
        menu: &mut ChildSpawnerCommands,
        label: &str,
        font: &Handle<Font>,
        bg: Color,
        text_color: Color,
        action: ContextMenuAction,
        inv_scale: f32,
    ) {
        menu.spawn((
            Button,
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(MENU_BUTTON_HEIGHT * inv_scale),
                padding: UiRect::horizontal(Val::Px(8.0 * inv_scale)),
                border_radius: BorderRadius::all(Val::Px(4.0 * inv_scale)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(bg),
            ContextMenuItem(action),
        ))
        .with_children(|btn| {
            btn.spawn((
                Text::new(label),
                TextFont {
                    font: bevy::text::FontSource::Handle(font.clone()),
                    font_size: bevy::text::FontSize::Px(MENU_FONT_SIZE_BODY * inv_scale),
                    ..default()
                },
                TextColor(text_color),
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
            ));
        });
    }

    fn spawn_node_menu(
        &mut self,
        node_id: &crate::audio::graph::NodeId,
        entity: Entity,
        name: &str,
        description: &str,
    ) {
        let inv_scale = self.inv_scale();
        let font = self.resources.font.clone();
        let asset_server_font = self.resources.asset_server.load(Theme::font_main());
        let node_id = *node_id;
        let display_name = crate::ui::widgets::node::format_module_display_name(name).into_owned();
        let desc_lines = crate::ui::widgets::markdown::parse_markdown_lines(
            description,
            self.resources.asset_server,
            NODE_DESC_FONT_SCALE,
        );

        self.spawn_menu_with_backdrop(NODE_MENU_WIDTH_PX, NODE_MENU_HEIGHT_PX, |menu| {
            menu.spawn((
                Text::new(display_name),
                TextFont {
                    font: bevy::text::FontSource::Handle(asset_server_font),
                    font_size: bevy::text::FontSize::Px(POPUP_FONT_SIZE_TITLE * inv_scale),
                    ..default()
                },
                TextColor(Theme::INK_PRIMARY),
                Node {
                    margin: UiRect::bottom(Val::Px(4.0 * inv_scale)),
                    ..default()
                },
            ));

            spawn_markdown_description(menu, &desc_lines, inv_scale);

            menu.spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(inv_scale),
                    margin: UiRect::vertical(Val::Px(4.0 * inv_scale)),
                    ..default()
                },
                BackgroundColor(Theme::CHASSIS_SEAM),
            ));

            Self::spawn_menu_button(
                menu,
                "Replace Node...",
                &font,
                ACTION_BTN_BG_REST,
                Theme::INK_PRIMARY,
                ContextMenuAction::OpenReplaceForNode(entity),
                inv_scale,
            );

            menu.spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(3.0 * inv_scale),
                    ..default()
                },
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
            ));

            Self::spawn_menu_button(
                menu,
                "Delete Node",
                &font,
                DESTRUCTIVE_BTN_BG_REST,
                Color::WHITE,
                ContextMenuAction::DeleteNode(node_id, entity),
                inv_scale,
            );
        });
    }

    fn spawn_parameter_menu(
        &mut self,
        node_id: &crate::audio::graph::NodeId,
        param_name: &str,
        label: &str,
    ) {
        let inv_scale = self.inv_scale();
        let font = self.resources.font.clone();
        let asset_server_font = self.resources.asset_server.load(Theme::font_main());
        let node_id = *node_id;
        let param_name = param_name.to_string();
        let label = label.to_string();

        self.spawn_menu_with_backdrop(COMPACT_MENU_WIDTH_PX, COMPACT_MENU_HEIGHT_PX, |menu| {
            menu.spawn((
                Text::new(label),
                TextFont {
                    font: bevy::text::FontSource::Handle(asset_server_font),
                    font_size: bevy::text::FontSize::Px(MENU_FONT_SIZE_BODY * inv_scale),
                    ..default()
                },
                TextColor(Theme::INK_PRIMARY),
                Node {
                    margin: UiRect::bottom(Val::Px(8.0 * inv_scale)),
                    ..default()
                },
            ));

            Self::spawn_menu_button(
                menu,
                "MIDI Learn...",
                &font,
                ACTION_BTN_BG_REST,
                Theme::INK_PRIMARY,
                ContextMenuAction::MidiLearn(node_id, param_name),
                inv_scale,
            );
        });
    }

    fn spawn_wire_menu(&mut self, wire_entity: Entity) {
        let inv_scale = self.inv_scale();
        let font = self.resources.font.clone();

        self.spawn_menu_with_backdrop(
            WIRE_MENU_WIDTH_PX,
            MENU_BUTTON_HEIGHT + POPUP_PADDING_PX * 2.0,
            |menu| {
                Self::spawn_menu_button(
                    menu,
                    "Delete Wire",
                    &font,
                    DESTRUCTIVE_BTN_BG_REST,
                    Color::WHITE,
                    ContextMenuAction::DeleteWire(wire_entity),
                    inv_scale,
                );
            },
        );
    }

    fn spawn_port_menu(&mut self, node_id: &crate::audio::graph::NodeId, pin: &str) {
        let inv_scale = self.inv_scale();
        let font = self.resources.font.clone();
        let asset_server_font = self.resources.asset_server.load(Theme::font_main());
        let node_id = *node_id;
        let pin = pin.to_string();

        self.spawn_menu_with_backdrop(COMPACT_MENU_WIDTH_PX, COMPACT_MENU_HEIGHT_PX, |menu| {
            menu.spawn((
                Text::new(format!("Port: {pin}")),
                TextFont {
                    font: bevy::text::FontSource::Handle(asset_server_font),
                    font_size: bevy::text::FontSize::Px(MENU_FONT_SIZE_BODY * inv_scale),
                    ..default()
                },
                TextColor(Theme::INK_PRIMARY),
                Node {
                    margin: UiRect::bottom(Val::Px(8.0 * inv_scale)),
                    ..default()
                },
            ));

            Self::spawn_menu_button(
                menu,
                "Disconnect Wires",
                &font,
                ACTION_BTN_BG_REST,
                Theme::INK_PRIMARY,
                ContextMenuAction::DisconnectPort(node_id, pin),
                inv_scale,
            );
        });
    }
}

fn spawn_markdown_description(
    menu: &mut ChildSpawnerCommands,
    desc_lines: &[crate::ui::widgets::markdown::MarkdownLine],
    inv_scale: f32,
) {
    menu.spawn((
        Node {
            width: Val::Percent(100.0),
            max_height: Val::Px(NODE_DESC_MAX_HEIGHT_PX * inv_scale),
            flex_direction: FlexDirection::Column,
            overflow: Overflow::clip_y(),
            margin: UiRect::bottom(Val::Px(10.0 * inv_scale)),
            ..default()
        },
        ScrollContainer::default(),
        Interaction::default(),
        bevy::ui::RelativeCursorPosition::default(),
    ))
    .with_children(|scroll_container| {
        scroll_container
            .spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    ..default()
                },
                Visibility::default(),
                InheritedVisibility::default(),
                ViewVisibility::default(),
            ))
            .with_children(|content| {
                for line in desc_lines {
                    let Some((first, rest)) = line.spans.split_first() else {
                        continue;
                    };
                    content
                        .spawn((
                            Node {
                                width: Val::Percent(100.0),
                                margin: scale_ui_rect(line.margin, inv_scale),
                                ..default()
                            },
                            Text::new(first.text.clone()),
                            TextFont {
                                font: bevy::text::FontSource::Handle(first.font.clone()),
                                font_size: bevy::text::FontSize::Px(first.font_size * inv_scale),
                                ..default()
                            },
                            TextColor(first.color),
                            crate::ui::widgets::markdown::MarkdownText,
                            Visibility::default(),
                            InheritedVisibility::default(),
                            ViewVisibility::default(),
                        ))
                        .with_children(|text_parent| {
                            for span in rest {
                                text_parent.spawn((
                                    TextSpan::new(span.text.clone()),
                                    TextFont {
                                        font: bevy::text::FontSource::Handle(span.font.clone()),
                                        font_size: bevy::text::FontSize::Px(
                                            span.font_size * inv_scale,
                                        ),
                                        ..default()
                                    },
                                    TextColor(span.color),
                                    crate::ui::widgets::markdown::MarkdownText,
                                ));
                            }
                        });
                }
            });
    });
}

pub fn spawn_context_menu(
    commands: &mut Commands,
    position: Vec2,
    context: &MenuContext,
    search_query: &str,
    resources: ContextMenuResources,
    overlay_cam: Entity,
    window_query: &Query<&Window>,
) {
    let window_size = window_query.iter().next().map(|w| (w.width(), w.height()));
    let mut ctx = SpawnContext {
        commands,
        position,
        resources: &resources,
        overlay_cam,
        window_size,
    };

    match context {
        MenuContext::Global => {
            spawn_global_menu(
                ctx.commands,
                search_query,
                ctx.resources,
                ctx.overlay_cam,
                ctx.window_size,
                (None, ctx.resources.expanded_size),
            );
        }
        MenuContext::ReplaceSelected { count } => {
            spawn_global_menu(
                ctx.commands,
                search_query,
                ctx.resources,
                ctx.overlay_cam,
                ctx.window_size,
                (Some(*count), ctx.resources.expanded_size),
            );
        }
        MenuContext::Node {
            node_id,
            entity,
            name,
            description,
        } => {
            ctx.spawn_node_menu(node_id, *entity, name, description);
        }
        MenuContext::Parameter {
            node_id,
            entity: _,
            param_name,
            label,
        } => {
            ctx.spawn_parameter_menu(node_id, param_name, label);
        }
        MenuContext::Wire { entity } => {
            ctx.spawn_wire_menu(*entity);
        }
        MenuContext::Port {
            node_id,
            pin,
            entity: _,
        } => {
            ctx.spawn_port_menu(node_id, pin);
        }
    }
}
