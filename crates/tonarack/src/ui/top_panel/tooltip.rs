//! Zero-clutter live hover tooltip bar below `TopPanel` explaining each icon and active mode.

use bevy::prelude::*;
use vut::Interaction;

use super::{
    EditMenu, FileMenu,
    hud_scale::{top_panel_font, top_panel_node},
};
use crate::{
    audio::music::Transport,
    ui::{
        theme::{CableViewMode, CanvasToolMode, FixedThemeSurface, Theme, WorkspaceThemeMode},
        widgets::keyboard::VirtualKeyboardRoot,
    },
};

const TOOLTIP_DEFAULT_RIGHT_PX: f32 = 10.0;
const TOOLTIP_TOP_PX: f32 = 56.0;
const TOOLTIP_EDGE_MARGIN_PX: f32 = 8.0;
const TOOLTIP_CHAR_WIDTH_EST_PX: f32 = 6.8;
const TOOLTIP_EST_HEIGHT_PX: f32 = 24.0;
const KNOB_TOOLTIP_GAP_PX: f32 = 8.0;
const MIN_HUD_UI_SCALE: f32 = 0.20;
const MAX_HUD_UI_SCALE: f32 = 5.0;
const DEFAULT_VIEWPORT_WIDTH_PX: f32 = 1600.0;
const TOOLTIP_PAD_X_PX: f32 = 9.0;
const TOOLTIP_PAD_Y_PX: f32 = 4.0;
const TOOLTIP_RADIUS_PX: f32 = 4.5;
const TOOLTIP_BORDER_PX: f32 = 1.0;
const TOOLTIP_FONT_SIZE_PX: f32 = 11.0;
const TOOLTIP_Z_INDEX: i32 = 215;
const TOOLTIP_BG: Color = Color::srgba(0.082, 0.094, 0.122, 0.94);
const TOOLTIP_BORDER: Color = Color::srgb(0.24, 0.28, 0.36);

/// Identifies which `TopPanel` control owns a hover tooltip caption.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub enum TopPanelTooltipKind {
    PlayPause,
    Loop,
    BeatPosition,
    FileMenu,
    EditMenu,
    FilesBrowser,
    AddModule,
    Keyboard,
    Presets,
    SelectTool,
    CableMode,
    ThemeToggle,
    HelpGuide,
    BpmDown,
    BpmDisplay,
    BpmUp,
}

/// Live workspace mode snapshot passed to [`TopPanelTooltipKind::caption`].
#[derive(Debug, Clone, Copy)]
pub struct TooltipModeSnapshot {
    pub is_playing: bool,
    pub loop_enabled: bool,
    pub kb_visible: bool,
    pub box_select: bool,
    pub cable_mode: CableViewMode,
    pub theme_mode: WorkspaceThemeMode,
}

impl TopPanelTooltipKind {
    /// Resolves the live state-aware tooltip text for this top-bar button.
    #[must_use]
    pub const fn caption(self, snap: TooltipModeSnapshot) -> &'static str {
        match self {
            Self::PlayPause => {
                if snap.is_playing {
                    "Pause Transport  ·  Space"
                } else {
                    "Play Transport  ·  Space"
                }
            }
            Self::Loop => {
                if snap.loop_enabled {
                    "Loop: ON"
                } else {
                    "Loop: Off"
                }
            }
            Self::BeatPosition => "Transport Bar.Beat  ·  Click to Rewind to 1.1",
            Self::FileMenu => "File  ·  Save, Load, WAV",
            Self::EditMenu => "Edit  ·  Undo & Redo",
            Self::FilesBrowser => "Files  ·  Samples  ·  Ctrl+B",
            Self::AddModule => "Add Module",
            Self::Keyboard => {
                if snap.kb_visible {
                    "Hide Keyboard & Drum Pads"
                } else {
                    "Keyboard & Drum Pads"
                }
            }
            Self::Presets => "Preset Library",
            Self::SelectTool => {
                if snap.box_select {
                    "Box Select: ON  ·  B"
                } else {
                    "Box Select  ·  B"
                }
            }
            Self::CableMode => match snap.cable_mode {
                CableViewMode::Smart => "Cables: Smart  ·  C",
                CableViewMode::Front => "Cables: Front  ·  C",
                CableViewMode::Minimal => "Cables: Minimal  ·  C",
            },
            Self::ThemeToggle => match snap.theme_mode {
                WorkspaceThemeMode::Light => "Dark Mode  ·  Ctrl+T",
                WorkspaceThemeMode::Dark => "Light Mode  ·  Ctrl+T",
            },
            Self::HelpGuide => "Quick Guide & Shortcuts  ·  ?",
            Self::BpmDown => "Tempo -1 BPM",
            Self::BpmDisplay => "Tempo (BPM)  ·  Click to Type or Drag",
            Self::BpmUp => "Tempo +1 BPM",
        }
    }
}

/// Marker for the floating tooltip container rendered directly under `TopPanel`.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct TopPanelTooltip;

/// Marker for the live caption text inside [`TopPanelTooltip`].
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct TopPanelTooltipText;

/// Spawns the hidden, zoom-invariant floating hover tooltip pill underneath `TopPanel`.
pub(super) fn spawn_top_panel_tooltip(commands: &mut Commands, mono_font: &Handle<Font>) {
    commands
        .spawn((
            TopPanelTooltip,
            FixedThemeSurface,
            top_panel_node(Node {
                position_type: PositionType::Absolute,
                left: Val::Auto,
                right: Val::Px(TOOLTIP_DEFAULT_RIGHT_PX),
                top: Val::Px(TOOLTIP_TOP_PX),
                display: Display::None,
                padding: UiRect::axes(Val::Px(TOOLTIP_PAD_X_PX), Val::Px(TOOLTIP_PAD_Y_PX)),
                border: UiRect::all(Val::Px(TOOLTIP_BORDER_PX)),
                border_radius: BorderRadius::all(Val::Px(TOOLTIP_RADIUS_PX)),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            }),
            BackgroundColor(TOOLTIP_BG),
            BorderColor::from(TOOLTIP_BORDER),
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
            bevy::camera::visibility::RenderLayers::layer(1),
            GlobalZIndex(TOOLTIP_Z_INDEX),
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .with_children(|pill| {
            pill.spawn((
                TopPanelTooltipText,
                FixedThemeSurface,
                Text::new(""),
                top_panel_font(mono_font, TOOLTIP_FONT_SIZE_PX),
                TextLayout::no_wrap(),
                TextColor(Theme::TEXT_PRIMARY),
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
                bevy::camera::visibility::RenderLayers::layer(1),
            ));
        });
}

type TooltipStateResources<'w> = (
    Option<Res<'w, Transport>>,
    Option<Res<'w, CanvasToolMode>>,
    Option<Res<'w, CableViewMode>>,
    Option<Res<'w, WorkspaceThemeMode>>,
    Option<Res<'w, UiScale>>,
);

type DropdownDisplayQuery<'w, 's> = Query<
    'w,
    's,
    &'static Node,
    (
        Or<(With<FileMenu>, With<EditMenu>)>,
        Without<TopPanelTooltip>,
    ),
>;

type TooltipButtonQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static TopPanelTooltipKind,
        &'static Interaction,
        Option<&'static bevy::ui::UiGlobalTransform>,
        Option<&'static ComputedNode>,
    ),
>;

type HoveredKnobQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static crate::ui::widgets::knob::Knob,
        &'static Interaction,
        Option<&'static bevy::ui::UiGlobalTransform>,
        Option<&'static ComputedNode>,
    ),
    Without<TopPanelTooltipKind>,
>;

type TooltipNodeQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Node,
        &'static mut super::TopPanelBaseNode,
        Option<&'static ComputedNode>,
    ),
    (With<TopPanelTooltip>, Without<FileMenu>, Without<EditMenu>),
>;

type TooltipRenderQueries<'w, 's> = (
    TooltipNodeQuery<'w, 's>,
    Query<'w, 's, &'static mut Text, With<TopPanelTooltipText>>,
);

type TooltipHoverQueries<'w, 's> = (TooltipButtonQuery<'w, 's>, HoveredKnobQuery<'w, 's>);

fn format_knob_tooltip(knob: &crate::ui::widgets::knob::Knob) -> String {
    let unit = crate::ui::widgets::knob::KnobValueUnit::from_param_name(&knob.param_name);
    let label = crate::ui::widgets::knob::format_knob_label(&knob.label);
    let formatted = unit.format(knob.value);
    format!("{label}  ·  {formatted}")
}

type BlockingModalQuery<'w, 's> = Query<
    'w,
    's,
    (),
    (
        Or<(
            With<crate::ui::widgets::documentation_modal::DocumentationModal>,
            With<crate::ui::library_browser::LibraryBrowserModal>,
            With<crate::ui::context_menu::ContextMenuDialog>,
        )>,
        Without<TopPanelTooltip>,
    ),
>;

type TooltipOverlayQueries<'w, 's> = (
    DropdownDisplayQuery<'w, 's>,
    BlockingModalQuery<'w, 's>,
    Query<'w, 's, &'static Visibility, With<VirtualKeyboardRoot>>,
);

/// Shows a crisp live tooltip pill anchored beneath the hovered `TopPanel` icon,
/// or a sharp full-size numeric readout pill near any hovered/dragged rotary knob.
pub fn sync_top_panel_tooltip(
    (transport, tool_mode, cable_mode, theme_mode, ui_scale): TooltipStateResources,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    (dropdowns_q, modals_q, kb_q): TooltipOverlayQueries,
    (hovered_q, knob_q): TooltipHoverQueries,
    (mut tooltip_q, mut text_q): TooltipRenderQueries,
) {
    let any_dropdown_open =
        dropdowns_q.iter().any(|n| n.display != Display::None) || !modals_q.is_empty();
    let hovered_btn = if any_dropdown_open {
        None
    } else {
        hovered_q
            .iter()
            .find(|(_, inter, _, _)| **inter == Interaction::Hovered)
    };

    let scale_factor = windows
        .iter()
        .next()
        .map_or(1.0, |w| w.scale_factor().max(0.1));
    let viewport_w = windows
        .iter()
        .next()
        .map_or(DEFAULT_VIEWPORT_WIDTH_PX, |w| w.width().max(1.0));
    let clamped_ui = ui_scale
        .as_deref()
        .map_or(1.0, |s| s.0.clamp(MIN_HUD_UI_SCALE, MAX_HUD_UI_SCALE));
    let inv_scale = 1.0 / clamped_ui;

    let (caption, anchor_logical): (String, Option<(f32, f32)>) =
        if let Some((kind, _, ugt_opt, cn_opt)) = hovered_btn {
            let (is_playing, loop_enabled) = transport
                .as_deref()
                .map_or((false, false), |t| (t.is_playing, t.loop_enabled));
            let text = kind.caption(TooltipModeSnapshot {
                is_playing,
                loop_enabled,
                kb_visible: kb_q.iter().any(|v| *v == Visibility::Visible),
                box_select: CanvasToolMode::resolve(tool_mode.as_deref()).is_box_select(),
                cable_mode: CableViewMode::resolve(cable_mode.as_deref()),
                theme_mode: WorkspaceThemeMode::resolve(theme_mode.as_deref()),
            });
            let anchor = ugt_opt.map(|ugt| {
                let cx = ugt.translation.x / scale_factor;
                let btn_bot = cn_opt.map_or(TOOLTIP_TOP_PX, |cn| {
                    (ugt.translation.y + cn.size().y * 0.5) / scale_factor + 8.0
                });
                (cx, btn_bot.max(TOOLTIP_TOP_PX))
            });
            (text.to_string(), anchor)
        } else if !any_dropdown_open
            && let Some((knob, _, ugt_opt, cn_opt)) = knob_q
                .iter()
                .find(|(_, inter, _, _)| **inter == Interaction::Pressed)
                .or_else(|| {
                    knob_q
                        .iter()
                        .find(|(_, inter, _, _)| **inter == Interaction::Hovered)
                })
        {
            let text = format_knob_tooltip(knob);
            let anchor = ugt_opt.map(|ugt| {
                let cx = ugt.translation.x / scale_factor;
                let half_h = cn_opt.map_or(24.0, |cn| cn.size().y * 0.5 / scale_factor);
                let top_above = ugt.translation.y / scale_factor
                    - half_h
                    - TOOLTIP_EST_HEIGHT_PX
                    - KNOB_TOOLTIP_GAP_PX;
                let clamped_y = if top_above >= TOOLTIP_TOP_PX + 4.0 {
                    top_above
                } else {
                    ugt.translation.y / scale_factor + half_h + KNOB_TOOLTIP_GAP_PX + 14.0
                };
                (cx, clamped_y)
            });
            (text, anchor)
        } else {
            for (mut node, mut base, _) in &mut tooltip_q {
                if node.display != Display::None {
                    node.display = Display::None;
                    base.0.display = Display::None;
                }
            }
            return;
        };

    let est_w = (caption.chars().count() as f32)
        .mul_add(TOOLTIP_CHAR_WIDTH_EST_PX, TOOLTIP_PAD_X_PX * 2.0 + 4.0)
        .max(60.0);

    for (mut node, mut base, _) in &mut tooltip_q {
        if node.display != Display::Flex {
            node.display = Display::Flex;
            base.0.display = Display::Flex;
        }
        let (next_left, next_right, next_top) = if let Some((cx, top_logical)) = anchor_logical {
            let max_left =
                (viewport_w - est_w - TOOLTIP_EDGE_MARGIN_PX).max(TOOLTIP_EDGE_MARGIN_PX);
            let left_logical = (cx - est_w * 0.5).clamp(TOOLTIP_EDGE_MARGIN_PX, max_left);
            (Val::Px(left_logical), Val::Auto, Val::Px(top_logical))
        } else {
            (
                Val::Auto,
                Val::Px(TOOLTIP_DEFAULT_RIGHT_PX),
                Val::Px(TOOLTIP_TOP_PX),
            )
        };
        let scaled_left = match next_left {
            Val::Px(v) => Val::Px(v * inv_scale),
            other => other,
        };
        let scaled_right = match next_right {
            Val::Px(v) => Val::Px(v * inv_scale),
            other => other,
        };
        let scaled_top = match next_top {
            Val::Px(v) => Val::Px(v * inv_scale),
            other => other,
        };
        if base.0.left != next_left || base.0.right != next_right || base.0.top != next_top {
            base.0.left = next_left;
            base.0.right = next_right;
            base.0.top = next_top;
        }
        if node.left != scaled_left || node.right != scaled_right || node.top != scaled_top {
            node.left = scaled_left;
            node.right = scaled_right;
            node.top = scaled_top;
        }
    }
    for mut txt in &mut text_q {
        if txt.0 != caption {
            txt.0.clone_from(&caption);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tooltip_anchors_under_hovered_button_and_formats_knob_readout() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins(AssetPlugin::default())
            .init_asset::<Font>()
            .insert_resource(UiScale(1.0))
            .add_systems(Update, sync_top_panel_tooltip);

        app.world_mut().spawn((
            Window {
                resolution: (1600u32, 960u32).into(),
                ..default()
            },
            bevy::window::PrimaryWindow,
        ));
        let asset_server = app.world().resource::<AssetServer>().clone();
        let font = asset_server.load(Theme::font_main());
        let tt_entity = app
            .world_mut()
            .spawn((
                TopPanelTooltip,
                Node {
                    position_type: PositionType::Absolute,
                    display: Display::None,
                    ..default()
                },
                super::super::TopPanelBaseNode(Node {
                    position_type: PositionType::Absolute,
                    display: Display::None,
                    ..default()
                }),
            ))
            .id();
        let tt_text = app
            .world_mut()
            .spawn((
                TopPanelTooltipText,
                Text::new(""),
                TextFont {
                    font: bevy::text::FontSource::Handle(font),
                    ..default()
                },
            ))
            .id();
        let btn_entity = app
            .world_mut()
            .spawn((
                TopPanelTooltipKind::FilesBrowser,
                Interaction::Hovered,
                bevy::ui::UiGlobalTransform::from(bevy::math::Affine2::from_translation(
                    Vec2::new(1228.0, 30.0),
                )),
            ))
            .id();

        app.update();

        let tt_node = app.world().get::<Node>(tt_entity).expect("tooltip node");
        assert_eq!(tt_node.display, Display::Flex);
        assert_eq!(tt_node.right, Val::Auto);
        let Val::Px(left_px) = tt_node.left else {
            panic!(
                "expected absolute anchored Val::Px left, got {:?}",
                tt_node.left
            );
        };
        assert!(
            (left_px - 1228.0).abs() < 200.0,
            "tooltip must center near hovered icon x=1228 (got left={left_px})"
        );
        let text_str = &app.world().get::<Text>(tt_text).expect("tooltip text").0;
        assert!(
            text_str.contains("Files"),
            "got tooltip caption: {text_str}"
        );

        // Clear button hover & hover a knob: full-size numeric readout pill appears.
        *app.world_mut()
            .get_mut::<Interaction>(btn_entity)
            .expect("btn interaction") = Interaction::None;
        let knob = crate::ui::widgets::knob::Knob {
            param_name: "cutoff".to_string(),
            label: "Cutoff".to_string(),
            value: 1200.0,
            min: 20.0,
            max: 20000.0,
            default_value: 1000.0,
            effective_value: 1200.0,
        };
        let formatted_tip = format_knob_tooltip(&knob);
        assert!(formatted_tip.contains("Cutoff") && formatted_tip.contains("1.2"));
        app.world_mut().spawn((
            knob,
            Interaction::Hovered,
            bevy::ui::UiGlobalTransform::from(bevy::math::Affine2::from_translation(Vec2::new(
                640.0, 420.0,
            ))),
        ));
        app.update();
        let knob_text = &app.world().get::<Text>(tt_text).expect("tooltip text").0;
        assert!(
            knob_text.contains("Cutoff") && knob_text.contains("1.2"),
            "expected formatted knob readout tooltip, got: {knob_text}"
        );
    }
}
