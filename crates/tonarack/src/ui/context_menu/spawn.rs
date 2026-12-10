use bevy::prelude::*;
use vut::{Button, Interaction};

use super::{
    global_menu::spawn_global_menu,
    state::{
        ContextMenu, ContextMenuAction, ContextMenuBackdrop, ContextMenuDialog, ContextMenuItem,
        MenuContext,
    },
};
use crate::{core::module::ModuleRegistry, ui::theme::Theme};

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
const NODE_MENU_WIDTH_PX: f32 = 256.0;
const NODE_MENU_HEIGHT_PX: f32 = 228.0;
const MIN_CLAMPED_MENU_WIDTH_PX: f32 = 220.0;
const COMPACT_MENU_WIDTH_PX: f32 = 200.0;
const COMPACT_MENU_HEIGHT_PX: f32 = 68.0;
const WIRE_MENU_WIDTH_PX: f32 = 150.0;
const NODE_DESC_FONT_SCALE: f32 = 0.85;
const POPUP_FONT_SIZE_TITLE: f32 = 16.0;
const MENU_FONT_SIZE_BODY: f32 = 14.0;
const MENU_BUTTON_HEIGHT: f32 = 28.0;
const MAX_DESC_CHARS: usize = 68;
const TRUNCATE_DESC_CHARS: usize = 65;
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
    pub category_filter: super::state::ModuleCategoryFilter,
    pub selected_index: usize,
    pub node_is_bypassed: bool,
    pub node_is_collapsed: bool,
}

/// Removes parenthetical internal Rust struct identifiers such as `(AdditiveNode)` or `(AudioModMatrix)`
/// while keeping normal user-facing audio acronyms like `(LFO)`, `(MIDI)`, `(FM)`, or `(dB)`.
fn strip_internal_struct_parens(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(open) = rest.find('(') {
        let after_open = &rest[open + 1..];
        let Some(close) = after_open.find(')') else {
            out.push_str(rest);
            return out;
        };
        let inside = after_open[..close].trim();
        let is_single_ident = !inside.is_empty()
            && inside
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_');
        let has_inner_camel = inside
            .as_bytes()
            .windows(2)
            .any(|w| w[0].is_ascii_lowercase() && w[1].is_ascii_uppercase());
        let starts_upper = inside
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_uppercase);
        if is_single_ident && starts_upper && has_inner_camel {
            let prefix = &rest[..open];
            out.push_str(prefix.trim_end_matches(' '));
            rest = &after_open[close + 1..];
            if !rest.is_empty()
                && !rest.starts_with([' ', ',', '.', ';', ':', ')', ']'])
                && !out.ends_with(' ')
            {
                out.push(' ');
            }
        } else {
            out.push_str(&rest[..=(open + 1 + close)]);
            rest = &after_open[close + 1..];
        }
    }
    out.push_str(rest);
    out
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
        let output = strip_internal_struct_parens(&output);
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

/// Returns sorted module keys matching `search_query` and `category` in exact visual grid order
/// (canonical alphabetical order matching spawned `GlobalMenuModuleCard` siblings).
#[must_use]
pub fn visible_grid_modules<'a>(
    registry: &'a ModuleRegistry,
    search_query: &str,
    category: super::state::ModuleCategoryFilter,
) -> Vec<&'a str> {
    let query_lower = search_query.trim().to_ascii_lowercase();
    let query_alnum = alnum_lowercase(&query_lower);
    let mut items: Vec<&'a str> = registry
        .modules
        .keys()
        .map(String::as_str)
        .filter(|name| {
            if !category.matches(name) {
                return false;
            }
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
    items.sort_unstable();
    items
}

/// Returns the best initial highlighted card index inside `visible_items` for `search_query`.
#[must_use]
pub(super) fn best_match_index_in_grid(visible_items: &[&str], search_query: &str) -> usize {
    let query_lower = search_query.trim().to_ascii_lowercase();
    if query_lower.is_empty() || visible_items.is_empty() {
        return 0;
    }
    let rank = |name: &str| -> u8 {
        let lower = name.to_ascii_lowercase();
        let disp = crate::ui::widgets::node::format_module_display_name(name).to_ascii_lowercase();
        if lower == query_lower || disp == query_lower {
            0
        } else if lower.starts_with(&query_lower) || disp.starts_with(&query_lower) {
            1
        } else {
            2
        }
    };
    visible_items
        .iter()
        .enumerate()
        .min_by_key(|&(idx, name)| (rank(name), idx))
        .map_or(0, |(idx, _)| idx)
}

struct SpawnContext<'a, 'w, 's> {
    commands: &'a mut Commands<'w, 's>,
    position: Vec2,
    resources: &'a ContextMenuResources<'a>,
    overlay_cam: Entity,
    window_size: Option<(f32, f32)>,
}

struct MenuBtnColors {
    bg: Color,
    text: Color,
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
        let clamped_width = self.window_size.map_or(width, |(win_w, _)| {
            let max_w = (win_w - WINDOW_CLAMP_MARGIN_PX * 2.0).max(MIN_CLAMPED_MENU_WIDTH_PX);
            width.min(max_w)
        });
        self.clamp_position(clamped_width, estimated_height);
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
                            width: Val::Px(clamped_width * inv_scale),
                            flex_direction: FlexDirection::Column,
                            padding: UiRect::all(Val::Px(POPUP_PADDING_PX * inv_scale)),
                            border: UiRect::all(Val::Px(POPUP_BORDER_PX * inv_scale)),
                            border_radius: BorderRadius::all(Val::Px(POPUP_RADIUS_PX * inv_scale)),
                            overflow: Overflow::clip(),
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
        Self::spawn_menu_button_inner(
            menu,
            label,
            None,
            font,
            MenuBtnColors {
                bg,
                text: text_color,
            },
            action,
            inv_scale,
        );
    }

    fn spawn_menu_button_inner(
        menu: &mut ChildSpawnerCommands,
        label: &str,
        icon: Option<crate::ui::widgets::svg_icons::SvgIconKind>,
        font: &Handle<Font>,
        colors: MenuBtnColors,
        action: ContextMenuAction,
        inv_scale: f32,
    ) {
        menu.spawn((
            Button,
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(MENU_BUTTON_HEIGHT * inv_scale),
                padding: UiRect::horizontal(Val::Px(8.0 * inv_scale)),
                column_gap: Val::Px(6.0 * inv_scale),
                border_radius: BorderRadius::all(Val::Px(4.0 * inv_scale)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(colors.bg),
            ContextMenuItem(action),
        ))
        .with_children(|btn| {
            if let Some(icon_kind) = icon {
                crate::ui::widgets::svg_icons::spawn_svg_icon(
                    btn,
                    icon_kind,
                    13.0 * inv_scale,
                    colors.text,
                );
            }
            btn.spawn((
                Text::new(label),
                TextFont {
                    font: bevy::text::FontSource::Handle(font.clone()),
                    font_size: bevy::text::FontSize::Px(MENU_FONT_SIZE_BODY * inv_scale),
                    ..default()
                },
                TextColor(colors.text),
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
        let short_desc = extract_short_description(description);

        let node_is_bypassed = self.resources.node_is_bypassed;
        let node_is_collapsed = self.resources.node_is_collapsed;
        let docs_title = display_name.clone();
        let docs_md = description.to_string();

        self.spawn_menu_with_backdrop(NODE_MENU_WIDTH_PX, NODE_MENU_HEIGHT_PX, |menu| {
            menu.spawn((
                Text::new(display_name),
                TextFont {
                    font: bevy::text::FontSource::Handle(asset_server_font.clone()),
                    font_size: bevy::text::FontSize::Px(POPUP_FONT_SIZE_TITLE * inv_scale),
                    ..default()
                },
                TextColor(Theme::INK_PRIMARY),
                Node {
                    margin: UiRect::bottom(Val::Px(2.0 * inv_scale)),
                    ..default()
                },
            ));

            menu.spawn((
                Text::new(short_desc),
                TextFont {
                    font: bevy::text::FontSource::Handle(asset_server_font),
                    font_size: bevy::text::FontSize::Px(
                        MENU_FONT_SIZE_BODY * NODE_DESC_FONT_SCALE * inv_scale,
                    ),
                    ..default()
                },
                TextColor(Theme::INK_SECONDARY),
                Node {
                    margin: UiRect::bottom(Val::Px(2.0 * inv_scale)),
                    ..default()
                },
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
            ));

            menu.spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(inv_scale),
                    margin: UiRect::vertical(Val::Px(4.0 * inv_scale)),
                    ..default()
                },
                BackgroundColor(Theme::CHASSIS_SEAM),
            ));

            let bypass_label = if node_is_bypassed { "Enable" } else { "Bypass" };
            let collapse_label = if node_is_collapsed {
                "Expand"
            } else {
                "Collapse"
            };
            let collapse_icon = if node_is_collapsed {
                crate::ui::widgets::svg_icons::SvgIconKind::ExpandPlus
            } else {
                crate::ui::widgets::svg_icons::SvgIconKind::CollapseMinus
            };
            let spacer = |m: &mut ChildSpawnerCommands| {
                m.spawn((
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Px(3.0 * inv_scale),
                        ..default()
                    },
                    Pickable::IGNORE,
                    bevy::ui::FocusPolicy::Pass,
                ));
            };

            Self::spawn_menu_button_inner(
                menu,
                "Duplicate",
                Some(crate::ui::widgets::svg_icons::SvgIconKind::CopyDuplicate),
                &font,
                MenuBtnColors {
                    bg: ACTION_BTN_BG_REST,
                    text: Theme::INK_PRIMARY,
                },
                ContextMenuAction::DuplicateNode(node_id),
                inv_scale,
            );
            spacer(menu);
            menu.spawn((
                Node {
                    width: Val::Percent(100.0),
                    flex_direction: FlexDirection::Row,
                    column_gap: Val::Px(3.0 * inv_scale),
                    ..default()
                },
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
            ))
            .with_children(|row| {
                Self::spawn_menu_button_inner(
                    row,
                    bypass_label,
                    Some(crate::ui::widgets::svg_icons::SvgIconKind::PowerBypass),
                    &font,
                    MenuBtnColors {
                        bg: ACTION_BTN_BG_REST,
                        text: Theme::INK_PRIMARY,
                    },
                    ContextMenuAction::ToggleBypassNode(node_id, entity),
                    inv_scale,
                );
                Self::spawn_menu_button_inner(
                    row,
                    collapse_label,
                    Some(collapse_icon),
                    &font,
                    MenuBtnColors {
                        bg: ACTION_BTN_BG_REST,
                        text: Theme::INK_PRIMARY,
                    },
                    ContextMenuAction::ToggleCollapseNode(node_id, entity),
                    inv_scale,
                );
            });
            spacer(menu);
            Self::spawn_menu_button_inner(
                menu,
                "Replace",
                Some(crate::ui::widgets::svg_icons::SvgIconKind::SwapReplace),
                &font,
                MenuBtnColors {
                    bg: ACTION_BTN_BG_REST,
                    text: Theme::INK_PRIMARY,
                },
                ContextMenuAction::OpenReplaceForNode(entity),
                inv_scale,
            );
            spacer(menu);
            Self::spawn_menu_button_inner(
                menu,
                "Docs",
                Some(crate::ui::widgets::svg_icons::SvgIconKind::HelpQuestion),
                &font,
                MenuBtnColors {
                    bg: ACTION_BTN_BG_REST,
                    text: Theme::INK_PRIMARY,
                },
                ContextMenuAction::OpenModuleDocs {
                    title: docs_title,
                    markdown: docs_md,
                },
                inv_scale,
            );
            spacer(menu);
            Self::spawn_menu_button_inner(
                menu,
                "Delete",
                Some(crate::ui::widgets::svg_icons::SvgIconKind::TrashDelete),
                &font,
                MenuBtnColors {
                    bg: DESTRUCTIVE_BTN_BG_REST,
                    text: Color::WHITE,
                },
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

            Self::spawn_menu_button_inner(
                menu,
                "MIDI Learn",
                Some(crate::ui::widgets::svg_icons::SvgIconKind::PianoKeys),
                &font,
                MenuBtnColors {
                    bg: ACTION_BTN_BG_REST,
                    text: Theme::INK_PRIMARY,
                },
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
                Self::spawn_menu_button_inner(
                    menu,
                    "Delete",
                    Some(crate::ui::widgets::svg_icons::SvgIconKind::TrashDelete),
                    &font,
                    MenuBtnColors {
                        bg: DESTRUCTIVE_BTN_BG_REST,
                        text: Color::WHITE,
                    },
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
