//! Calm borderless, scrollable, zoom-invariant module documentation modal.

use bevy::{
    ecs::world::CommandQueue,
    input::{ButtonState, keyboard::Key},
    prelude::*,
    window::PrimaryWindow,
};
use vut::{Button, Interaction};

use crate::ui::{
    theme::Theme,
    widgets::scroll_container::{ScrollContainer, ScrollThumb},
};

/// Marker component for the documentation modal overlay.
#[derive(Component, Debug)]
pub struct DocumentationModal;

/// Marker component for the centered dialog window inside `DocumentationModal`.
#[derive(Component, Debug)]
pub struct DocumentationModalWindow;

/// Alias preserving backwards compatibility for `DocModalWindow` queries.
pub type DocModalWindow = DocumentationModalWindow;

/// Marker component for the close button on the documentation modal.
#[derive(Component, Debug)]
pub struct CloseDocButton;

/// Baseline (`UiScale == 1.0`) `Node` metrics for zoom-invariant documentation modal layout.
#[derive(Component, Debug, Clone)]
pub struct DocModalBaseNode(pub Node);

/// Baseline (`UiScale == 1.0`) pixel font size for zoom-invariant documentation text.
#[derive(Component, Debug, Clone, Copy)]
pub struct DocModalBaseFont(pub f32);

/// Cached `(clamped_scale, viewport)` preventing redundant per-frame modal scaling.
#[derive(Debug, Default)]
pub struct DocModalScaleCache {
    last_scale: f32,
    last_viewport: Vec2,
}

/// Global Z-index for `DocumentationModal` (above `LibraryBrowser` 300, below `FileSelector` 320).
pub const MODAL_Z_INDEX: i32 = 310;

const MODAL_OVERLAY_BG: Color = Color::srgba(0.10, 0.12, 0.15, 0.42);
const MODAL_WINDOW_BG: Color = Theme::CHASSIS_ALUMINUM;
const MODAL_WINDOW_BORDER_COLOR: Color = Theme::CHASSIS_BORDER;
const SCROLL_THUMB_COLOR: Color = Color::srgba(0.30, 0.33, 0.38, 0.38);

const MODAL_WINDOW_WIDTH: f32 = 620.0;
const MODAL_WINDOW_HEIGHT: f32 = 540.0;
const MODAL_WINDOW_MAX_WIDTH_PCT: f32 = 92.0;
const MODAL_WINDOW_MAX_HEIGHT_PCT: f32 = 86.0;
const MODAL_VIEWPORT_W_RATIO: f32 = 0.92;
const MODAL_VIEWPORT_H_RATIO: f32 = 0.86;
const MIN_MODAL_UI_SCALE: f32 = 0.20;
const MAX_MODAL_UI_SCALE: f32 = 5.0;
const SCALE_SYNC_EPS: f32 = 1e-4;

const MODAL_WINDOW_PADDING: f32 = 22.0;
const MODAL_WINDOW_BORDER_PX: f32 = 1.5;
const MODAL_WINDOW_RADIUS: f32 = 8.0;
const MODAL_HEADER_MARGIN_BOTTOM: f32 = 14.0;
const MODAL_HEADER_FONT_SIZE: f32 = 21.0;
const MODAL_CLOSE_BUTTON_SIZE: f32 = 32.0;
const MODAL_CLOSE_BUTTON_RADIUS: f32 = 6.0;
const MODAL_CLOSE_ICON_SIZE: f32 = 13.0;
const MODAL_BODY_PAD_RIGHT: f32 = 10.0;
const MODAL_BODY_ROW_GAP: f32 = 6.0;
const THUMB_RIGHT_PX: f32 = 1.0;
const THUMB_TOP_PX: f32 = 4.0;
const THUMB_WIDTH_PX: f32 = 3.5;
const THUMB_INIT_HEIGHT_PX: f32 = 42.0;
const THUMB_RADIUS_PX: f32 = 2.0;
const FULL_PERCENT: f32 = 100.0;

#[inline]
const fn clamp_ui_scale(raw: f32) -> f32 {
    if raw.is_finite() && raw > 0.0 {
        raw.clamp(MIN_MODAL_UI_SCALE, MAX_MODAL_UI_SCALE)
    } else {
        1.0
    }
}

#[inline]
fn inverse_modal_scale(ui_scale: Option<&UiScale>) -> f32 {
    1.0 / ui_scale.map_or(1.0, |s| clamp_ui_scale(s.0))
}

const fn scale_val(val: Val, s: f32) -> Val {
    match val {
        Val::Px(v) => Val::Px(v * s),
        other => other,
    }
}

const fn scale_rect(r: UiRect, s: f32) -> UiRect {
    UiRect {
        left: scale_val(r.left, s),
        right: scale_val(r.right, s),
        top: scale_val(r.top, s),
        bottom: scale_val(r.bottom, s),
    }
}

const fn scale_corner(c: bevy::ui::CornerRadius, s: f32) -> bevy::ui::CornerRadius {
    bevy::ui::CornerRadius {
        x: scale_val(c.x, s),
        y: scale_val(c.y, s),
    }
}

const fn scale_radius(r: BorderRadius, s: f32) -> BorderRadius {
    BorderRadius {
        top_left: scale_corner(r.top_left, s),
        top_right: scale_corner(r.top_right, s),
        bottom_right: scale_corner(r.bottom_right, s),
        bottom_left: scale_corner(r.bottom_left, s),
    }
}

const fn apply_scaled_node_fields(
    dst: &mut Node,
    base: &Node,
    inv: f32,
    preserve_scroll_top: bool,
) {
    dst.left = scale_val(base.left, inv);
    dst.right = scale_val(base.right, inv);
    if !preserve_scroll_top {
        dst.top = scale_val(base.top, inv);
    }
    dst.bottom = scale_val(base.bottom, inv);
    dst.width = scale_val(base.width, inv);
    dst.height = scale_val(base.height, inv);
    dst.margin = scale_rect(base.margin, inv);
    dst.padding = scale_rect(base.padding, inv);
    dst.border = scale_rect(base.border, inv);
    dst.row_gap = scale_val(base.row_gap, inv);
    dst.column_gap = scale_val(base.column_gap, inv);
    dst.border_radius = scale_radius(base.border_radius, inv);
}

fn doc_node(base: Node, inv_scale: f32) -> (Node, DocModalBaseNode) {
    let mut scaled = base.clone();
    apply_scaled_node_fields(&mut scaled, &base, inv_scale, false);
    (scaled, DocModalBaseNode(base))
}

fn doc_font(font: &Handle<Font>, base_px: f32, inv_scale: f32) -> (TextFont, DocModalBaseFont) {
    (
        TextFont {
            font: bevy::text::FontSource::Handle(font.clone()),
            font_size: bevy::text::FontSize::Px(base_px * inv_scale),
            ..default()
        },
        DocModalBaseFont(base_px),
    )
}

/// Omits a leading `# <Title>` / `# <Title> Module` heading when it duplicates the modal title.
fn strip_redundant_leading_h1<'a>(content: &'a str, title: &str) -> &'a str {
    let trimmed = content.trim_start();
    let Some(rest_after_hash) = trimmed.strip_prefix("# ") else {
        return content;
    };
    let (h1_line, remainder) = rest_after_hash
        .split_once('\n')
        .unwrap_or((rest_after_hash, ""));
    let h1_norm = h1_line.trim();
    let h1_core = h1_norm
        .strip_suffix(" Module")
        .or_else(|| h1_norm.strip_suffix(" Node"))
        .unwrap_or(h1_norm)
        .trim();
    if h1_core.eq_ignore_ascii_case(title.trim()) {
        remainder.trim_start_matches(['\r', '\n'])
    } else {
        content
    }
}

/// Spawns a zoom-invariant, scrollable documentation modal with the given title and markdown body.
pub fn spawn_documentation_modal(
    commands: &mut Commands,
    asset_server: &AssetServer,
    title: &str,
    content: &str,
    overlay_cam: Entity,
) {
    let title_owned = title.to_string();
    let font_header = asset_server.load(Theme::font_main());
    let trimmed_body = strip_redundant_leading_h1(content, title);
    let parsed_lines = super::markdown::parse_markdown_lines(trimmed_body, asset_server, 1.0);

    commands.queue(move |world: &mut World| {
        let already_open = world
            .query_filtered::<Entity, With<DocumentationModal>>()
            .iter(world)
            .next()
            .is_some();
        if already_open {
            return;
        }
        let inv_scale = inverse_modal_scale(world.get_resource::<UiScale>());
        let mut queue = CommandQueue::default();
        let mut inner_commands = Commands::new(&mut queue, world);
        spawn_documentation_modal_inner(
            &mut inner_commands,
            &font_header,
            &title_owned,
            &parsed_lines,
            overlay_cam,
            inv_scale,
        );
        queue.apply(world);
    });
}

fn spawn_documentation_modal_inner(
    commands: &mut Commands,
    font_header: &Handle<Font>,
    title: &str,
    lines: &[super::markdown::MarkdownLine],
    overlay_cam: Entity,
    inv_scale: f32,
) {
    let modal = spawn_modal_overlay(commands, overlay_cam);
    let win = spawn_modal_window(commands, modal, inv_scale);
    spawn_header_row(commands, font_header, win, title, inv_scale);

    let scroll = commands
        .spawn((
            doc_node(
                Node {
                    width: Val::Percent(FULL_PERCENT),
                    min_height: Val::Px(0.0),
                    flex_basis: Val::Px(0.0),
                    flex_grow: 1.0,
                    flex_shrink: 1.0,
                    overflow: Overflow::clip_y(),
                    flex_direction: FlexDirection::Column,
                    ..default()
                },
                inv_scale,
            ),
            ScrollContainer::default(),
            bevy::ui::RelativeCursorPosition::default(),
            Interaction::default(),
        ))
        .id();

    let body = commands
        .spawn((
            doc_node(
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    top: Val::Px(0.0),
                    width: Val::Percent(FULL_PERCENT),
                    padding: UiRect::right(Val::Px(MODAL_BODY_PAD_RIGHT)),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(MODAL_BODY_ROW_GAP),
                    ..default()
                },
                inv_scale,
            ),
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .id();

    let thumb = commands
        .spawn((
            doc_node(
                Node {
                    position_type: PositionType::Absolute,
                    right: Val::Px(THUMB_RIGHT_PX),
                    top: Val::Px(THUMB_TOP_PX),
                    width: Val::Px(THUMB_WIDTH_PX),
                    height: Val::Px(THUMB_INIT_HEIGHT_PX),
                    border_radius: BorderRadius::all(Val::Px(THUMB_RADIUS_PX)),
                    ..default()
                },
                inv_scale,
            ),
            BackgroundColor(SCROLL_THUMB_COLOR),
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
            ScrollThumb,
        ))
        .id();

    commands.entity(scroll).add_child(body);
    commands.entity(scroll).add_child(thumb);
    commands.entity(win).add_child(scroll);

    spawn_scaled_markdown_lines(commands, body, lines, inv_scale);
}

fn spawn_scaled_markdown_lines(
    commands: &mut Commands,
    parent: Entity,
    lines: &[super::markdown::MarkdownLine],
    inv_scale: f32,
) {
    commands.entity(parent).with_children(|p| {
        for line in lines {
            let Some((first, rest)) = line.spans.split_first() else {
                continue;
            };
            p.spawn((
                doc_node(
                    Node {
                        width: Val::Percent(FULL_PERCENT),
                        margin: line.margin,
                        ..default()
                    },
                    inv_scale,
                ),
                Text::new(first.text.clone()),
                doc_font(&first.font, first.font_size, inv_scale),
                TextColor(first.color),
                super::markdown::MarkdownText,
            ))
            .with_children(|text_parent| {
                for span in rest {
                    text_parent.spawn((
                        bevy::prelude::TextSpan::new(span.text.clone()),
                        doc_font(&span.font, span.font_size, inv_scale),
                        TextColor(span.color),
                        super::markdown::MarkdownText,
                    ));
                }
            });
        }
    });
}

fn spawn_modal_overlay(commands: &mut Commands, overlay_cam: Entity) -> Entity {
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(FULL_PERCENT),
                height: Val::Percent(FULL_PERCENT),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(MODAL_OVERLAY_BG),
            GlobalZIndex(MODAL_Z_INDEX),
            DocumentationModal,
            UiTargetCamera(overlay_cam),
            bevy::camera::visibility::RenderLayers::layer(1),
            bevy::ui::FocusPolicy::Block,
            Interaction::default(),
        ))
        .id()
}

fn spawn_modal_window(commands: &mut Commands, modal: Entity, inv_scale: f32) -> Entity {
    let win = commands
        .spawn((
            doc_node(
                Node {
                    width: Val::Px(MODAL_WINDOW_WIDTH),
                    height: Val::Px(MODAL_WINDOW_HEIGHT),
                    max_width: Val::Percent(MODAL_WINDOW_MAX_WIDTH_PCT),
                    max_height: Val::Percent(MODAL_WINDOW_MAX_HEIGHT_PCT),
                    flex_direction: FlexDirection::Column,
                    padding: UiRect::all(Val::Px(MODAL_WINDOW_PADDING)),
                    border: UiRect::all(Val::Px(MODAL_WINDOW_BORDER_PX)),
                    border_radius: BorderRadius::all(Val::Px(MODAL_WINDOW_RADIUS)),
                    overflow: Overflow::clip_y(),
                    ..default()
                },
                inv_scale,
            ),
            BackgroundColor(MODAL_WINDOW_BG),
            BorderColor::from(MODAL_WINDOW_BORDER_COLOR),
            DocumentationModalWindow,
            bevy::ui::FocusPolicy::Block,
            Interaction::default(),
        ))
        .id();
    commands.entity(modal).add_child(win);
    win
}

fn spawn_header_row(
    commands: &mut Commands,
    font_header: &Handle<Font>,
    win: Entity,
    title: &str,
    inv_scale: f32,
) {
    commands.entity(win).with_children(|win_builder| {
        win_builder
            .spawn(doc_node(
                Node {
                    width: Val::Percent(FULL_PERCENT),
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    margin: UiRect::bottom(Val::Px(MODAL_HEADER_MARGIN_BOTTOM)),
                    ..default()
                },
                inv_scale,
            ))
            .with_children(|header| {
                header.spawn((
                    Text::new(title),
                    doc_font(font_header, MODAL_HEADER_FONT_SIZE, inv_scale),
                    TextColor(Theme::INK_PRIMARY),
                ));

                header
                    .spawn((
                        Button,
                        doc_node(
                            Node {
                                width: Val::Px(MODAL_CLOSE_BUTTON_SIZE),
                                height: Val::Px(MODAL_CLOSE_BUTTON_SIZE),
                                border_radius: BorderRadius::all(Val::Px(
                                    MODAL_CLOSE_BUTTON_RADIUS,
                                )),
                                justify_content: JustifyContent::Center,
                                align_items: AlignItems::Center,
                                ..default()
                            },
                            inv_scale,
                        ),
                        BackgroundColor(Color::NONE),
                        CloseDocButton,
                    ))
                    .with_children(|btn| {
                        let icon = super::svg_icons::spawn_svg_icon(
                            btn,
                            super::svg_icons::SvgIconKind::CloseX,
                            MODAL_CLOSE_ICON_SIZE * inv_scale,
                            Theme::INK_SECONDARY,
                        );
                        btn.commands().entity(icon).insert(DocModalBaseNode(Node {
                            width: Val::Px(MODAL_CLOSE_ICON_SIZE),
                            height: Val::Px(MODAL_CLOSE_ICON_SIZE),
                            flex_shrink: 0.0,
                            ..default()
                        }));
                    });
            });
    });
}

type DocCloseQuery<'w, 's> = Query<
    'w,
    's,
    (&'static Interaction, &'static mut BackgroundColor),
    (Changed<Interaction>, With<CloseDocButton>),
>;

/// Handles close button, `Escape`, and backdrop click closing on `DocumentationModal`.
pub fn handle_doc_modal_interactions(
    mut commands: Commands,
    mut close_query: DocCloseQuery,
    modal_query: Query<(Entity, Ref<Interaction>), With<DocumentationModal>>,
    win_query: Query<&Interaction, With<DocumentationModalWindow>>,
    keyboard: Option<Res<ButtonInput<KeyCode>>>,
    mut key_events: Option<MessageReader<bevy::input::keyboard::KeyboardInput>>,
    (theme_mode, mut escape_latch): (
        Option<Res<crate::ui::theme::WorkspaceThemeMode>>,
        Option<ResMut<crate::ui::keybindings::EscapeKeyLatch>>,
    ),
) {
    if modal_query.is_empty() {
        return;
    }

    let palette = crate::ui::theme::WorkspaceThemeMode::resolve(theme_mode.as_deref()).palette();
    let mut close_clicked = false;
    for (interaction, mut bg) in &mut close_query {
        match *interaction {
            Interaction::Pressed => close_clicked = true,
            Interaction::Hovered => bg.0 = palette.chassis_keycap_hover,
            Interaction::None => bg.0 = Color::NONE,
        }
    }

    let esc_pressed = keyboard
        .as_ref()
        .is_some_and(|kb| kb.just_pressed(KeyCode::Escape))
        || key_events.as_mut().is_some_and(|ke| {
            ke.read().any(|ev| {
                ev.state == ButtonState::Pressed
                    && (ev.key_code == KeyCode::Escape || matches!(ev.logical_key, Key::Escape))
            })
        });

    let dialog_active = win_query
        .iter()
        .any(|i| matches!(*i, Interaction::Pressed | Interaction::Hovered));
    let backdrop_clicked = !dialog_active
        && !close_clicked
        && modal_query
            .iter()
            .any(|(_, inter)| inter.is_changed() && *inter == Interaction::Pressed);

    if close_clicked || esc_pressed || backdrop_clicked {
        if esc_pressed && let Some(ref mut latch) = escape_latch {
            latch.consume();
        }
        for (entity, _) in &modal_query {
            commands.entity(entity).try_despawn();
        }
    }
}

type DocModalAddedQuery<'w, 's> =
    Query<'w, 's, (), Or<(Added<DocModalBaseNode>, Added<DocumentationModalWindow>)>>;
type DocChildNodeQuery<'w, 's> = Query<
    'w,
    's,
    (&'static mut Node, &'static DocModalBaseNode),
    Without<DocumentationModalWindow>,
>;

/// Keeps `DocumentationModal` and all rendered markdown typography zoom-invariant under `UiScale`.
pub fn sync_doc_modal_hud_scale(
    (ui_scale, window_q): (Option<Res<UiScale>>, Query<&Window, With<PrimaryWindow>>),
    added_q: DocModalAddedQuery,
    mut win_q: Query<(&mut Node, &DocModalBaseNode), With<DocumentationModalWindow>>,
    mut child_q: DocChildNodeQuery,
    mut font_q: Query<(&mut TextFont, &DocModalBaseFont)>,
    mut cache: Local<DocModalScaleCache>,
) {
    if win_q.is_empty() {
        return;
    }
    let clamped = ui_scale.map_or(1.0, |s| clamp_ui_scale(s.0));
    let viewport = window_q.iter().next().map_or(Vec2::ZERO, |w| {
        Vec2::new(w.width().max(1.0), w.height().max(1.0))
    });
    let changed = (clamped - cache.last_scale).abs() > SCALE_SYNC_EPS
        || (viewport - cache.last_viewport).length_squared() > SCALE_SYNC_EPS;
    if !changed && added_q.is_empty() {
        return;
    }
    cache.last_scale = clamped;
    cache.last_viewport = viewport;

    let inv = 1.0 / clamped;
    let (screen_w, screen_h) = if viewport.x > 0.0 && viewport.y > 0.0 {
        (
            MODAL_WINDOW_WIDTH.min(viewport.x * MODAL_VIEWPORT_W_RATIO),
            MODAL_WINDOW_HEIGHT.min(viewport.y * MODAL_VIEWPORT_H_RATIO),
        )
    } else {
        (MODAL_WINDOW_WIDTH, MODAL_WINDOW_HEIGHT)
    };

    for (mut node, base) in &mut win_q {
        node.width = Val::Px(screen_w * inv);
        node.height = Val::Px(screen_h * inv);
        node.padding = scale_rect(base.0.padding, inv);
        node.border = scale_rect(base.0.border, inv);
        node.border_radius = scale_radius(base.0.border_radius, inv);
    }

    for (mut node, base) in &mut child_q {
        let keep_top = base.0.position_type == PositionType::Absolute && node.top != Val::Px(0.0);
        apply_scaled_node_fields(&mut node, &base.0, inv, keep_top);
    }

    for (mut font, base) in &mut font_q {
        let target = bevy::text::FontSize::Px(base.0 * inv);
        if font.font_size != target {
            font.font_size = target;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_documentation_modal_z_scroll_and_inverse_scale() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins(AssetPlugin::default())
            .init_asset::<Font>()
            .insert_resource(UiScale(2.0));

        let overlay_cam = app.world_mut().spawn(crate::ui::editor::OverlayCamera).id();
        let asset_server = app.world().resource::<AssetServer>().clone();
        {
            let mut commands = app.world_mut().commands();
            spawn_documentation_modal(
                &mut commands,
                &asset_server,
                "Oscillator",
                "# Oscillator Module\nLine 1\nLine 2",
                overlay_cam,
            );
        }
        app.update();

        let z = app
            .world_mut()
            .query_filtered::<&GlobalZIndex, With<DocumentationModal>>()
            .single(app.world())
            .expect("DocumentationModal must exist")
            .0;
        assert_eq!(z, MODAL_Z_INDEX);

        let win_node = app
            .world_mut()
            .query_filtered::<&Node, With<DocumentationModalWindow>>()
            .single(app.world())
            .expect("DocumentationModalWindow must exist");
        assert_eq!(win_node.width, Val::Px(MODAL_WINDOW_WIDTH * 0.5));
        assert_eq!(win_node.height, Val::Px(MODAL_WINDOW_HEIGHT * 0.5));

        let scroll_count = app
            .world_mut()
            .query_filtered::<Entity, (
                With<ScrollContainer>,
                With<bevy::ui::RelativeCursorPosition>,
            )>()
            .iter(app.world())
            .count();
        assert_eq!(scroll_count, 1);
        assert_eq!(
            strip_redundant_leading_h1("# Oscillator Module\nBody", "Oscillator"),
            "Body"
        );
    }
}
