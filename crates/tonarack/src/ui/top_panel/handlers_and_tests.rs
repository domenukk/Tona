use bevy::prelude::*;
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
use rfd::FileDialog;
use vut::{Button, Interaction};

use super::{
    AddModuleMenuButton, BpmDecreaseButton, BpmDirectEditState, BpmDisplay, BpmIncreaseButton,
    CABLE_MINIMAL_ACTIVE_BG, CABLE_MINIMAL_HOVER_BG, CABLE_MINIMAL_ICON,
    CLEAR_CONFIRM_TIMEOUT_SECS, CableModeButton, ClearButtonText, ClearConfirmState, EditMenu,
    EditMenuButton, EditMenuItemRedo, EditMenuItemUndo, FileMenu, FileMenuButton,
    FileMenuItemClear, FileMenuItemCollectAndSave, FileMenuItemExport, FileMenuItemLoad,
    FileMenuItemSave, KEYBOARD_ACTIVE_BG, KEYBOARD_ACTIVE_HOVER_BG, KEYBOARD_ACTIVE_ICON_DARK,
    KEYBOARD_ACTIVE_ICON_LIGHT, LOOP_ACTIVE_BG, LOOP_ACTIVE_HOVER_BG, LOOP_ACTIVE_ICON,
    PLAY_ACTIVE_BG, PLAY_ACTIVE_HOVER_BG, PLAY_ACTIVE_ICON, PresetsMenuButton, SelectToolButton,
    ThemeToggleButton, TopPanelHoverButton, TopPanelMenuEntry, TransportLoopBeatText,
    TransportLoopButton, TransportLoopIcon, TransportPlayPauseButton, TransportPlayPauseIcon,
};
#[cfg(feature = "std")]
use crate::audio::persistence::{
    ClearGraphEvent, CollectAndSaveEvent, ExportEvent, SaveGraphEvent,
};
use crate::{
    audio::music::Transport,
    core::{data_model::GlobalSettings, state::TonaRackState},
    ui::{
        theme::{CableViewMode, CanvasToolMode, ThemePalette, WorkspaceThemeMode},
        widgets::svg_icons::{SvgIcon, SvgIconKind},
    },
};

/// Minimum BPM change that triggers a `BpmDisplay` text format update.
const BPM_DISPLAY_UPDATE_EPS: f32 = 0.05;
/// Default 4-bar loop end in beats (`4 bars × 4 beats`) applied when enabling loop from an invalid range.
const DEFAULT_FOUR_BAR_LOOP_BEATS: f64 = 16.0;
/// Default beats per bar when `time_sig_map` is empty.
const DEFAULT_BEATS_PER_BAR: u32 = 4;
/// Default cycle bars displayed on `TransportLoopBeatText` when `loop_enabled` is false.
const DEFAULT_CYCLE_BARS: u32 = 4;
/// Fallback viewport center when no primary window is available.
const FALLBACK_SCREEN_CENTER: Vec2 = Vec2::new(500.0, 320.0);
/// Minimum zoom denominator when mapping screen center to world space.
const MIN_SPAWN_ZOOM: f32 = 0.1;

type FileMenuData = (&'static mut Node, &'static Interaction);
type FileMenuFilter = (With<FileMenu>, Without<Button>, Without<EditMenu>);
type FileMenuQuery<'w, 's> = Query<'w, 's, FileMenuData, FileMenuFilter>;

type EditMenuData = (&'static mut Node, &'static Interaction);
type EditMenuFilter = (With<EditMenu>, Without<Button>, Without<FileMenu>);
type EditMenuQuery<'w, 's> = Query<'w, 's, EditMenuData, EditMenuFilter>;

type BpmDisplayData = (Entity, &'static Interaction, &'static mut Text);
type BpmDisplayFilter = (With<BpmDisplay>, Without<Button>);
type BpmDisplayQuery<'w, 's> = Query<'w, 's, BpmDisplayData, BpmDisplayFilter>;

/// Button that opens the add-module menu.
type AddModuleButtonFilter = With<AddModuleMenuButton>;

/// System param grouping queries to stay cleanly below Bevy's parameter limit.
#[derive(bevy::ecs::system::SystemParam, Debug)]
pub struct TopPanelQueries<'w, 's> {
    pub file_menu_btn: Query<'w, 's, Ref<'static, Interaction>, With<FileMenuButton>>,
    pub file_menu: FileMenuQuery<'w, 's>,

    pub edit_menu_btn: Query<'w, 's, Ref<'static, Interaction>, With<EditMenuButton>>,
    pub edit_menu: EditMenuQuery<'w, 's>,

    pub presets_menu_btn: Query<'w, 's, Ref<'static, Interaction>, With<PresetsMenuButton>>,
    pub add_module_btn: Query<'w, 's, Ref<'static, Interaction>, AddModuleButtonFilter>,
    pub select_tool_btn:
        Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<SelectToolButton>)>,
    pub cable_mode_btn:
        Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<CableModeButton>)>,
    pub theme_toggle_btn:
        Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<ThemeToggleButton>)>,
    pub play_pause_btn:
        Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<TransportPlayPauseButton>)>,
    pub loop_btn:
        Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<TransportLoopButton>)>,

    pub save_query:
        Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<FileMenuItemSave>)>,
    pub collect_query: Query<
        'w,
        's,
        &'static Interaction,
        (Changed<Interaction>, With<FileMenuItemCollectAndSave>),
    >,
    pub load_query:
        Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<FileMenuItemLoad>)>,
    pub export_query:
        Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<FileMenuItemExport>)>,
    pub clear_query:
        Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<FileMenuItemClear>)>,

    pub undo_query:
        Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<EditMenuItemUndo>)>,
    pub redo_query:
        Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<EditMenuItemRedo>)>,

    pub bpm_dec_query:
        Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<BpmDecreaseButton>)>,
    pub bpm_inc_query:
        Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<BpmIncreaseButton>)>,
    pub bpm_display_query: BpmDisplayQuery<'w, 's>,
    pub clear_text_query:
        Query<'w, 's, &'static mut Text, (With<ClearButtonText>, Without<BpmDisplay>)>,
}

#[derive(bevy::ecs::system::SystemParam)]
pub struct TopPanelParams<'w, 's> {
    pub commands: Commands<'w, 's>,
    pub queries: TopPanelQueries<'w, 's>,
    pub active_drag: Local<'s, Option<Entity>>,
    pub last_cursor_x: Local<'s, f32>,
    pub window_query: Query<'w, 's, &'static Window, With<bevy::window::PrimaryWindow>>,
    pub overlay_cam_query: Query<'w, 's, Entity, With<crate::ui::editor::OverlayCamera>>,
    pub existing_library_modal:
        Query<'w, 's, Entity, With<crate::ui::library_browser::LibraryBrowserModal>>,
    pub children_query: Query<'w, 's, &'static Children>,
    pub asset_server: Option<Res<'w, AssetServer>>,
    pub tonarack_state: Option<ResMut<'w, TonaRackState>>,
    pub save_events: MessageWriter<'w, SaveGraphEvent>,
    pub collect_events: MessageWriter<'w, CollectAndSaveEvent>,
    pub clear_events: MessageWriter<'w, ClearGraphEvent>,
    pub export_events: MessageWriter<'w, ExportEvent>,
    pub undo_events: MessageWriter<'w, crate::ui::undo::UndoEvent>,
    pub redo_events: MessageWriter<'w, crate::ui::undo::RedoEvent>,
    pub transport: ResMut<'w, Transport>,
    pub mouse_input: Res<'w, ButtonInput<MouseButton>>,
    pub clear_confirm: ResMut<'w, ClearConfirmState>,
    pub time: Res<'w, Time>,
}

impl std::fmt::Debug for TopPanelParams<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TopPanelParams")
            .field("active_drag", &self.active_drag)
            .field("last_cursor_x", &self.last_cursor_x)
            .finish_non_exhaustive()
    }
}

/// Cached visual snapshot preventing per-frame allocations in [`sync_top_panel_transport_hud`].
#[derive(Debug, Default)]
pub struct TransportHudSnapshot {
    initialized: bool,
    last_playing: bool,
    last_loop_enabled: bool,
    last_dark: bool,
    last_bar: u32,
    last_beat: u32,
    last_shown_bpm: f32,
    fmt_buf: String,
}

type PlayPauseBtnVisualQuery<'w, 's> = Query<
    'w,
    's,
    (&'static Interaction, &'static mut BackgroundColor),
    (With<TransportPlayPauseButton>, Without<TransportLoopButton>),
>;
type LoopBtnVisualQuery<'w, 's> = Query<
    'w,
    's,
    (&'static Interaction, &'static mut BackgroundColor),
    (With<TransportLoopButton>, Without<TransportPlayPauseButton>),
>;
type PlayPauseIconQuery<'w, 's> =
    Query<'w, 's, &'static mut SvgIcon, (With<TransportPlayPauseIcon>, Without<TransportLoopIcon>)>;
type LoopIconQuery<'w, 's> =
    Query<'w, 's, &'static mut SvgIcon, (With<TransportLoopIcon>, Without<TransportPlayPauseIcon>)>;
type LoopBeatTextQuery<'w, 's> =
    Query<'w, 's, &'static mut Text, (With<TransportLoopBeatText>, Without<BpmDisplay>)>;
type BpmTextSyncQuery<'w, 's> =
    Query<'w, 's, &'static mut Text, (With<BpmDisplay>, Without<TransportLoopBeatText>)>;

/// Computes the 1-based `(bar, beat)` display coordinates (`1.1`..`4.4` in 4/4, `1.1`..`4.7` in 7/8).
#[must_use]
fn compute_loop_bar_beat(transport: &Transport) -> (u32, u32) {
    const QUARTER_NOTE_DENOM: f64 = 4.0;
    let (pulses_per_bar, denom) = transport
        .time_sig_map
        .iter()
        .rfind(|(pos, _, _)| *pos <= transport.position_beats.max(0.0))
        .map_or(
            (DEFAULT_BEATS_PER_BAR, DEFAULT_BEATS_PER_BAR),
            |(_, num, den)| (u32::from((*num).max(1)), u32::from((*den).max(1))),
        );
    let quarter_beats_per_pulse = QUARTER_NOTE_DENOM / f64::from(denom);
    let bar_len_beats = (f64::from(pulses_per_bar) * quarter_beats_per_pulse).max(0.25);

    let rel_beats = if transport.loop_enabled && transport.loop_end > transport.loop_start {
        let span = (transport.loop_end - transport.loop_start).max(0.25);
        (transport.position_beats - transport.loop_start).rem_euclid(span)
    } else {
        let cycle_beats = bar_len_beats * f64::from(DEFAULT_CYCLE_BARS);
        transport.position_beats.max(0.0).rem_euclid(cycle_beats)
    };

    let bar_idx = ((rel_beats / bar_len_beats).floor() as u32).min(98) + 1;
    let pulse_idx = ((rel_beats.rem_euclid(bar_len_beats) / quarter_beats_per_pulse).floor()
        as u32)
        .min(pulses_per_bar - 1)
        + 1;
    (bar_idx, pulse_idx)
}

type TransportHoverChangedQuery<'w, 's> = Query<
    'w,
    's,
    (),
    (
        Changed<Interaction>,
        Or<(With<TransportPlayPauseButton>, With<TransportLoopButton>)>,
    ),
>;

type TransportHudRes<'w> = (
    Option<Res<'w, Transport>>,
    Option<Res<'w, WorkspaceThemeMode>>,
    Option<Res<'w, BpmDirectEditState>>,
);

/// Synchronizes `Play/Pause`, `Loop`, `Bar.Beat`, and `BpmDisplay` widgets from [`Transport`]
/// with zero heap allocations whenever displayed values are unchanged.
pub fn sync_top_panel_transport_hud(
    (transport, theme_mode, bpm_edit): TransportHudRes,
    mut play_btn_q: PlayPauseBtnVisualQuery,
    mut loop_btn_q: LoopBtnVisualQuery,
    (mut play_icon_q, mut loop_icon_q): (PlayPauseIconQuery, LoopIconQuery),
    (mut beat_txt_q, mut bpm_txt_q): (LoopBeatTextQuery, BpmTextSyncQuery),
    hover_changed_q: TransportHoverChangedQuery,
    mut snap: Local<TransportHudSnapshot>,
) {
    let Some(transport) = transport else {
        return;
    };
    let mode = WorkspaceThemeMode::resolve(theme_mode.as_deref());
    let palette = mode.palette();
    let theme_changed = snap.last_dark != mode.is_dark();
    let transport_changed = transport.is_changed();
    if snap.initialized && !transport_changed && !theme_changed && hover_changed_q.is_empty() {
        return;
    }

    let is_playing = transport.is_playing;
    let loop_enabled = transport.loop_enabled;

    // Button background fills (reactive to playing/loop state + theme + hover)
    for (inter, mut bg) in &mut play_btn_q {
        let hovered = matches!(*inter, Interaction::Hovered | Interaction::Pressed);
        let target = match (is_playing, hovered) {
            (true, true) => PLAY_ACTIVE_HOVER_BG,
            (true, false) => PLAY_ACTIVE_BG,
            (false, true) => palette.chassis_keycap_hover,
            (false, false) => palette.chassis_keycap,
        };
        if bg.0 != target {
            bg.0 = target;
        }
    }
    for (inter, mut bg) in &mut loop_btn_q {
        let hovered = matches!(*inter, Interaction::Hovered | Interaction::Pressed);
        let target = match (loop_enabled, hovered) {
            (true, true) => LOOP_ACTIVE_HOVER_BG,
            (true, false) => LOOP_ACTIVE_BG,
            (false, true) => palette.chassis_keycap_hover,
            (false, false) => palette.chassis_keycap,
        };
        if bg.0 != target {
            bg.0 = target;
        }
    }

    if !snap.initialized || snap.last_playing != is_playing || theme_changed {
        let target_kind = if is_playing {
            SvgIconKind::PauseBars
        } else {
            SvgIconKind::PlayTriangle
        };
        let target_color = if is_playing {
            PLAY_ACTIVE_ICON
        } else {
            palette.ink_primary
        };
        for mut icon in &mut play_icon_q {
            if icon.kind != target_kind || icon.color != target_color {
                icon.kind = target_kind;
                icon.color = target_color;
            }
        }
        snap.last_playing = is_playing;
    }

    if !snap.initialized || snap.last_loop_enabled != loop_enabled || theme_changed {
        let target_color = if loop_enabled {
            LOOP_ACTIVE_ICON
        } else {
            palette.ink_primary
        };
        for mut icon in &mut loop_icon_q {
            if icon.color != target_color {
                icon.color = target_color;
            }
        }
        snap.last_loop_enabled = loop_enabled;
    }
    snap.last_dark = mode.is_dark();

    let (bar, beat) = compute_loop_bar_beat(&transport);
    if !snap.initialized || bar != snap.last_bar || beat != snap.last_beat {
        use std::fmt::Write as _;
        snap.fmt_buf.clear();
        if let Err(err) = write!(snap.fmt_buf, "{bar}.{beat}") {
            warn!("Failed to format transport beat readout: {err}");
        }
        for mut txt in &mut beat_txt_q {
            if txt.0 != snap.fmt_buf {
                txt.0.clone_from(&snap.fmt_buf);
            }
        }
        snap.last_bar = bar;
        snap.last_beat = beat;
    }

    let is_editing_bpm = bpm_edit.as_deref().is_some_and(|e| e.editing);
    if !is_editing_bpm
        && (!snap.initialized
            || (transport.bpm - snap.last_shown_bpm).abs() >= BPM_DISPLAY_UPDATE_EPS)
    {
        use std::fmt::Write as _;
        snap.fmt_buf.clear();
        if let Err(err) = write!(snap.fmt_buf, "{:.1}", transport.bpm) {
            warn!("Failed to format transport BPM readout: {err}");
        }
        for mut txt in &mut bpm_txt_q {
            if txt.0 != snap.fmt_buf {
                txt.0.clone_from(&snap.fmt_buf);
            }
        }
        snap.last_shown_bpm = transport.bpm;
    }

    snap.initialized = true;
}

type ToggleableTopBtnItem = (
    Ref<'static, Interaction>,
    &'static mut BackgroundColor,
    Option<&'static Children>,
    Has<crate::ui::widgets::keyboard::KeyboardToggleButton>,
    Has<SelectToolButton>,
    Has<CableModeButton>,
);
type HoverBtnVisualQuery<'w, 's> = Query<
    'w,
    's,
    (Ref<'static, Interaction>, &'static mut BackgroundColor),
    (
        With<TopPanelHoverButton>,
        Without<TopPanelMenuEntry>,
        Without<crate::ui::widgets::keyboard::KeyboardToggleButton>,
        Without<SelectToolButton>,
        Without<CableModeButton>,
    ),
>;
type ToggleableTopBtnQuery<'w, 's> = Query<
    'w,
    's,
    ToggleableTopBtnItem,
    (
        With<TopPanelHoverButton>,
        Without<TopPanelMenuEntry>,
        Or<(
            With<crate::ui::widgets::keyboard::KeyboardToggleButton>,
            With<SelectToolButton>,
            With<CableModeButton>,
        )>,
    ),
>;
type MenuEntryHoverQuery<'w, 's> = Query<
    'w,
    's,
    (&'static Interaction, &'static mut BackgroundColor),
    (
        Changed<Interaction>,
        With<TopPanelMenuEntry>,
        Without<TopPanelHoverButton>,
    ),
>;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct TopBarModeVisualCache {
    initialized: bool,
    kb_visible: bool,
    box_select: bool,
    cable_mode: CableViewMode,
    dark: bool,
}

const fn resolve_icon_btn_bg(
    palette: &ThemePalette,
    inter: Interaction,
    active_orange: bool,
) -> Color {
    match (active_orange, inter) {
        (true, Interaction::Hovered | Interaction::Pressed) => KEYBOARD_ACTIVE_HOVER_BG,
        (true, Interaction::None) => KEYBOARD_ACTIVE_BG,
        (false, Interaction::Pressed) => palette.top_bar_btn_pressed,
        (false, Interaction::Hovered) => palette.chassis_keycap_hover,
        (false, Interaction::None) => palette.chassis_keycap,
    }
}

const fn resolve_cable_btn_colors(
    palette: &ThemePalette,
    is_dark: bool,
    inter: Interaction,
    cable_mode: CableViewMode,
) -> (Color, Color) {
    let hovered = matches!(inter, Interaction::Hovered | Interaction::Pressed);
    let active_amber_icon = if is_dark {
        KEYBOARD_ACTIVE_ICON_DARK
    } else {
        KEYBOARD_ACTIVE_ICON_LIGHT
    };
    match cable_mode {
        CableViewMode::Smart => (
            resolve_icon_btn_bg(palette, inter, false),
            palette.ink_primary,
        ),
        CableViewMode::Front => (
            if hovered {
                KEYBOARD_ACTIVE_HOVER_BG
            } else {
                KEYBOARD_ACTIVE_BG
            },
            active_amber_icon,
        ),
        CableViewMode::Minimal => (
            if hovered {
                CABLE_MINIMAL_HOVER_BG
            } else {
                CABLE_MINIMAL_ACTIVE_BG
            },
            CABLE_MINIMAL_ICON,
        ),
    }
}

type TopBarModeResources<'w> = (
    Option<Res<'w, WorkspaceThemeMode>>,
    Option<Res<'w, CanvasToolMode>>,
    Option<Res<'w, CableViewMode>>,
);

/// Applies theme-aware tactile hover/press states and highlights active keyboard, select, and cable tools.
pub fn update_top_panel_hover_visuals(
    modes: TopBarModeResources,
    mut icon_btns: HoverBtnVisualQuery,
    mut menu_items: MenuEntryHoverQuery,
    kb_root_q: Query<&Visibility, With<crate::ui::widgets::keyboard::VirtualKeyboardRoot>>,
    mut toggle_btns: ToggleableTopBtnQuery,
    mut svg_q: Query<&mut SvgIcon>,
    mut cache: Local<TopBarModeVisualCache>,
) {
    let theme_mode = WorkspaceThemeMode::resolve(modes.0.as_deref());
    let tool_mode = CanvasToolMode::resolve(modes.1.as_deref());
    let cable_mode = CableViewMode::resolve(modes.2.as_deref());
    let palette = theme_mode.palette();

    let theme_changed = !cache.initialized || cache.dark != theme_mode.is_dark();
    for (inter, mut bg) in &mut icon_btns {
        if !theme_changed && !inter.is_changed() {
            continue;
        }
        let target = resolve_icon_btn_bg(&palette, *inter, false);
        if bg.0 != target {
            bg.0 = target;
        }
    }

    let next_snap = TopBarModeVisualCache {
        initialized: true,
        kb_visible: kb_root_q.iter().any(|v| *v == Visibility::Visible),
        box_select: tool_mode.is_box_select(),
        cable_mode,
        dark: theme_mode.is_dark(),
    };
    let any_inter_changed = toggle_btns.iter().any(|(inter, ..)| inter.is_changed());
    if *cache != next_snap || any_inter_changed {
        *cache = next_snap;
        let active_amber_icon = if next_snap.dark {
            KEYBOARD_ACTIVE_ICON_DARK
        } else {
            KEYBOARD_ACTIVE_ICON_LIGHT
        };
        for (inter, mut bg, children, is_kb, is_sel, is_cable) in &mut toggle_btns {
            let (target_bg, target_icon_col) = if is_cable {
                resolve_cable_btn_colors(&palette, next_snap.dark, *inter, cable_mode)
            } else {
                let active = (is_kb && next_snap.kb_visible) || (is_sel && next_snap.box_select);
                let icon_c = if active {
                    active_amber_icon
                } else {
                    palette.ink_primary
                };
                (resolve_icon_btn_bg(&palette, *inter, active), icon_c)
            };
            if bg.0 != target_bg {
                bg.0 = target_bg;
            }
            if let Some(children) = children {
                for child in children.iter() {
                    if let Ok(mut icon) = svg_q.get_mut(child)
                        && icon.color != target_icon_col
                    {
                        icon.color = target_icon_col;
                    }
                }
            }
        }
    }

    for (inter, mut bg) in &mut menu_items {
        let target = match *inter {
            Interaction::Pressed => palette.top_bar_btn_pressed,
            Interaction::Hovered => palette.chassis_keycap_hover,
            Interaction::None => Color::NONE,
        };
        if bg.0 != target {
            bg.0 = target;
        }
    }
}

/// Closes both File and Edit dropdown menus.
fn close_file_menu(queries: &mut TopPanelQueries) {
    if let Some((mut style, _)) = queries.file_menu.iter_mut().next()
        && style.display != Display::None
    {
        style.display = Display::None;
    }
    if let Some((mut style, _)) = queries.edit_menu.iter_mut().next()
        && style.display != Display::None
    {
        style.display = Display::None;
    }
}

/// Bundles event writers and state for the file menu handler.
struct FileMenuContext<'a, 'w, 's> {
    commands: &'a mut Commands<'w, 's>,
    overlay_cam: Option<Entity>,
    asset_server: Option<&'a AssetServer>,
    save_events: &'a mut MessageWriter<'w, SaveGraphEvent>,
    collect_events: &'a mut MessageWriter<'w, CollectAndSaveEvent>,
    clear_events: &'a mut MessageWriter<'w, ClearGraphEvent>,
    export_events: &'a mut MessageWriter<'w, ExportEvent>,
    clear_confirm: &'a mut ClearConfirmState,
    time: &'a Time,
}

fn handle_file_menu_items(queries: &mut TopPanelQueries, ctx: &mut FileMenuContext<'_, '_, '_>) {
    let save_pressed = queries
        .save_query
        .iter()
        .any(|i| *i == Interaction::Pressed);
    let collect_pressed = queries
        .collect_query
        .iter()
        .any(|i| *i == Interaction::Pressed);
    let load_pressed = queries
        .load_query
        .iter()
        .any(|i| *i == Interaction::Pressed);
    let clear_pressed = queries
        .clear_query
        .iter()
        .any(|i| *i == Interaction::Pressed);
    let export_pressed = queries
        .export_query
        .iter()
        .any(|i| *i == Interaction::Pressed);

    if save_pressed {
        info!("Save to Presets Pressed");
        ctx.save_events.write(SaveGraphEvent(None));
        close_file_menu(queries);
    }

    if collect_pressed {
        info!("Collect & Save Pressed");
        #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
        handle_collect_dialog(ctx.collect_events);
        #[cfg(target_os = "android")]
        handle_android_collect(ctx.collect_events);
        #[cfg(target_arch = "wasm32")]
        ctx.collect_events.write(CollectAndSaveEvent(None));
        close_file_menu(queries);
    }

    if load_pressed {
        info!("Saved Presets Pressed");
        if let (Some(overlay_cam), Some(asset_server)) = (ctx.overlay_cam, ctx.asset_server) {
            crate::ui::library_browser::spawn_library_browser_modal_with_filter(
                ctx.commands,
                asset_server,
                overlay_cam,
                crate::ui::library_browser::PresetCategoryFilter::Saved,
            );
        }
        close_file_menu(queries);
    }

    handle_clear_confirm(queries, ctx, clear_pressed);

    if export_pressed {
        info!("Export Pressed");
        #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
        handle_export_dialog(ctx.export_events);
        #[cfg(target_os = "android")]
        handle_android_export(ctx.export_events);
        #[cfg(target_arch = "wasm32")]
        ctx.export_events
            .write(wav_export_event("tona_export.wav".to_string()));
        close_file_menu(queries);
    }
}

fn handle_clear_confirm(
    queries: &mut TopPanelQueries,
    ctx: &mut FileMenuContext<'_, '_, '_>,
    clear_pressed: bool,
) {
    if clear_pressed {
        let elapsed = ctx.time.elapsed_secs_f64();
        if ctx
            .clear_confirm
            .pending_since
            .is_some_and(|t| elapsed - t < CLEAR_CONFIRM_TIMEOUT_SECS)
        {
            info!("Clear Confirmed");
            ctx.clear_events.write(ClearGraphEvent);
            ctx.clear_confirm.pending_since = None;
            for mut text in &mut queries.clear_text_query {
                **text = "Clear / New".to_string();
            }
            close_file_menu(queries);
        } else {
            ctx.clear_confirm.pending_since = Some(elapsed);
            for mut text in &mut queries.clear_text_query {
                **text = "Are you sure?".to_string();
            }
        }
    } else if let Some(pending_since) = ctx.clear_confirm.pending_since
        && ctx.time.elapsed_secs_f64() - pending_since >= CLEAR_CONFIRM_TIMEOUT_SECS
    {
        ctx.clear_confirm.pending_since = None;
        for mut text in &mut queries.clear_text_query {
            **text = "Clear / New".to_string();
        }
    }
}

#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
fn handle_collect_dialog(collect_events: &mut MessageWriter<CollectAndSaveEvent>) {
    if let Some(p) = FileDialog::new()
        .set_title("Collect Project Assets")
        .set_file_name("CollectedProject")
        .pick_folder()
    {
        collect_events.write(CollectAndSaveEvent(Some(p.to_string_lossy().into_owned())));
    }
}

#[cfg(target_os = "android")]
fn handle_android_collect(collect_events: &mut MessageWriter<CollectAndSaveEvent>) {
    if let Some(parent) = crate::audio::persistence::resolve_native_user_presets_dir()
        .and_then(|b| b.parent().map(std::path::Path::to_path_buf))
    {
        let out = parent.join("exports").join("CollectedProject");
        collect_events.write(CollectAndSaveEvent(Some(
            out.to_string_lossy().into_owned(),
        )));
    }
}

fn wav_export_event(path: String) -> ExportEvent {
    ExportEvent {
        path,
        options: audio_engine::io::ExportOptions {
            format: audio_engine::io::ExportFormat::Wav,
            ..Default::default()
        },
        range: None,
        spawn_cassette_parent: None,
    }
}

#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
fn handle_export_dialog(export_events: &mut MessageWriter<ExportEvent>) {
    if let Some(path) = FileDialog::new()
        .add_filter("WAV", &["wav"])
        .set_file_name("export.wav")
        .save_file()
        && let Some(s) = path.to_str()
    {
        export_events.write(wav_export_event(s.to_string()));
    }
}

#[cfg(target_os = "android")]
fn handle_android_export(export_events: &mut MessageWriter<ExportEvent>) {
    if let Some(parent) = crate::audio::persistence::resolve_native_user_presets_dir()
        .and_then(|b| b.parent().map(std::path::Path::to_path_buf))
    {
        let dir = parent.join("exports");
        match std::fs::create_dir_all(&dir) {
            Ok(()) => export_events.write(wav_export_event(
                dir.join("tona_export.wav").to_string_lossy().into_owned(),
            )),
            Err(err) => {
                warn!(
                    "Failed creating Android export dir {}: {err}",
                    dir.display()
                );
                return;
            }
        };
    }
}

/// Minimum allowed transport tempo in BPM.
const MIN_TRANSPORT_BPM: f32 = 20.0;
/// Maximum allowed transport tempo in BPM.
const MAX_TRANSPORT_BPM: f32 = 300.0;
/// Step increment/decrement applied by the top-bar BPM arrow buttons.
const BPM_BUTTON_STEP: f32 = 1.0;
/// BPM change per logical pixel dragged horizontally on `BpmDisplay`.
const BPM_DRAG_SCALE: f32 = 0.5;
/// Minimum horizontal cursor delta (px) before applying a BPM drag step.
const BPM_DRAG_EPSILON_PX: f32 = 0.001;

/// Bundles mutable BPM drag and state references for [`handle_bpm_drag_interaction`].
struct BpmDragContext<'a, 'w> {
    active_drag: &'a mut Option<Entity>,
    last_cursor_x: &'a mut f32,
    transport: &'a mut ResMut<'w, Transport>,
    tonarack_state: Option<&'a mut TonaRackState>,
}

fn sync_timeline_playing_state(tonarack_state: Option<&mut TonaRackState>, is_playing: bool) {
    let Some(state) = tonarack_state else {
        return;
    };
    if let Some(tl) = state.get_global_mut::<audio_engine::modules::timeline::TimelineState>() {
        if tl.playing != is_playing {
            tl.playing = is_playing;
        }
    } else {
        state.insert_global(Box::new(audio_engine::modules::timeline::TimelineState {
            playing: is_playing,
            ..Default::default()
        }));
    }
}

/// Handles `Play/Pause` and `Loop` transport button presses on `TopPanel`.
fn handle_transport_buttons(
    queries: &TopPanelQueries,
    transport: &mut Transport,
    tonarack_state: Option<&mut TonaRackState>,
) {
    if queries
        .play_pause_btn
        .iter()
        .any(|i| *i == Interaction::Pressed)
    {
        transport.is_playing = !transport.is_playing;
        sync_timeline_playing_state(tonarack_state, transport.is_playing);
    }

    if queries.loop_btn.iter().any(|i| *i == Interaction::Pressed) {
        transport.loop_enabled = !transport.loop_enabled;
        if transport.loop_enabled && transport.loop_end <= transport.loop_start {
            transport.loop_start = 0.0;
            transport.loop_end = DEFAULT_FOUR_BAR_LOOP_BEATS;
        }
    }
}

/// Persists the live BPM into `GlobalSettings` inside [`TonaRackState`] so subsequent
/// unrelated state edits never revert BPM via `sync_global_settings`.
fn sync_bpm_to_state(state: &mut TonaRackState, bpm: f32) {
    if let Some(settings) = state.get_global_mut::<GlobalSettings>() {
        if (settings.bpm - bpm).abs() > f32::EPSILON {
            settings.bpm = bpm;
        }
    } else {
        state.insert_global(Box::new(GlobalSettings {
            bpm,
            ..Default::default()
        }));
    }
}

/// Handles BPM drag interaction, button-based BPM changes, and `Transport` -> `BpmDisplay` sync.
fn handle_bpm_drag_interaction(
    queries: &mut TopPanelQueries,
    window_query: &Query<&Window, With<bevy::window::PrimaryWindow>>,
    mouse_input: &ButtonInput<MouseButton>,
    ctx: &mut BpmDragContext<'_, '_>,
) {
    let mut bpm_changed = false;
    let mut bpm_delta = 0.0;

    for interaction in &queries.bpm_dec_query {
        if *interaction == Interaction::Pressed {
            bpm_delta -= BPM_BUTTON_STEP;
            bpm_changed = true;
        }
    }

    for interaction in &queries.bpm_inc_query {
        if *interaction == Interaction::Pressed {
            bpm_delta += BPM_BUTTON_STEP;
            bpm_changed = true;
        }
    }

    let current_cursor_x = if let Some(window) = window_query.iter().next()
        && let Some(pos) = window.cursor_position()
    {
        pos.x
    } else {
        *ctx.last_cursor_x
    };

    if ctx.active_drag.is_none() {
        for (entity, interaction, _) in &queries.bpm_display_query {
            if *interaction == Interaction::Pressed {
                *ctx.active_drag = Some(entity);
                *ctx.last_cursor_x = current_cursor_x;
            }
        }
    }

    let mut applied_bpm_change = false;

    if let Some(entity) = *ctx.active_drag {
        if mouse_input.pressed(MouseButton::Left) {
            let delta = current_cursor_x - *ctx.last_cursor_x;
            *ctx.last_cursor_x = current_cursor_x;

            if delta.abs() > BPM_DRAG_EPSILON_PX {
                bpm_delta += delta * BPM_DRAG_SCALE;
                bpm_changed = true;
            }

            if bpm_changed {
                ctx.transport.bpm =
                    (ctx.transport.bpm + bpm_delta).clamp(MIN_TRANSPORT_BPM, MAX_TRANSPORT_BPM);
                applied_bpm_change = true;
                bpm_changed = false;
                bpm_delta = 0.0;
            }

            if let Ok((_, _, mut text)) = queries.bpm_display_query.get_mut(entity) {
                let formatted = format!("{:.1}", ctx.transport.bpm);
                if **text != formatted {
                    text.0 = formatted;
                }
            }
        } else {
            *ctx.active_drag = None;
        }
    }

    if bpm_changed {
        ctx.transport.bpm =
            (ctx.transport.bpm + bpm_delta).clamp(MIN_TRANSPORT_BPM, MAX_TRANSPORT_BPM);
        applied_bpm_change = true;
    }

    if applied_bpm_change && let Some(state) = ctx.tonarack_state.as_mut() {
        sync_bpm_to_state(state, ctx.transport.bpm);
    }

    if applied_bpm_change || ctx.transport.is_changed() {
        let formatted = format!("{:.1}", ctx.transport.bpm);
        for (_, _, mut text) in &mut queries.bpm_display_query {
            if **text != formatted {
                text.0.clone_from(&formatted);
            }
        }
    }
}

/// Toggles a menu's display between `None` and `Flex`.
const fn toggle_menu_display(style: &mut Node) {
    style.display = match style.display {
        Display::None => Display::Flex,
        _ => Display::None,
    };
}

/// Handles undo/redo edit menu item interactions.
fn handle_edit_menu_items(
    queries: &mut TopPanelQueries,
    undo_events: &mut MessageWriter<crate::ui::undo::UndoEvent>,
    redo_events: &mut MessageWriter<crate::ui::undo::RedoEvent>,
) {
    if queries
        .undo_query
        .iter()
        .any(|i| *i == Interaction::Pressed)
    {
        info!("Undo Pressed");
        undo_events.write(crate::ui::undo::UndoEvent);
        close_file_menu(queries);
    }

    if queries
        .redo_query
        .iter()
        .any(|i| *i == Interaction::Pressed)
    {
        info!("Redo Pressed");
        redo_events.write(crate::ui::undo::RedoEvent);
        close_file_menu(queries);
    }
}

/// Handles the top-bar `Select` (`CanvasToolMode`), `Cables` (`CableViewMode`), and `Theme` (`WorkspaceThemeMode`) buttons.
fn handle_workspace_mode_buttons(queries: &mut TopPanelQueries, commands: &mut Commands) {
    let toggle_select = queries
        .select_tool_btn
        .iter()
        .any(|i| *i == Interaction::Pressed);
    let cycle_cables = queries
        .cable_mode_btn
        .iter()
        .any(|i| *i == Interaction::Pressed);
    let toggle_theme = queries
        .theme_toggle_btn
        .iter()
        .any(|i| *i == Interaction::Pressed);
    if !toggle_select && !cycle_cables && !toggle_theme {
        return;
    }
    close_file_menu(queries);
    commands.queue(move |world: &mut World| {
        if toggle_select {
            let next = CanvasToolMode::resolve(world.get_resource::<CanvasToolMode>()).toggled();
            world.insert_resource(next);
        }
        if cycle_cables {
            let next = CableViewMode::resolve(world.get_resource::<CableViewMode>()).cycled();
            world.insert_resource(next);
        }
        if toggle_theme {
            let next =
                WorkspaceThemeMode::resolve(world.get_resource::<WorkspaceThemeMode>()).toggled();
            world.insert_resource(next);
            next.persist();
        }
    });
}

/// Handles the `+ Module` top-bar button and `Edit > + Add Module` menu item.
fn handle_add_module_menu(
    queries: &mut TopPanelQueries,
    commands: &mut Commands,
    window_query: &Query<&Window, With<bevy::window::PrimaryWindow>>,
) {
    let pressed = queries
        .add_module_btn
        .iter()
        .any(|i| i.is_changed() && *i == Interaction::Pressed);
    if !pressed {
        return;
    }

    close_file_menu(queries);

    let screen_center = window_query
        .iter()
        .next()
        .map_or(FALLBACK_SCREEN_CENTER, |w| {
            Vec2::new(w.width() * 0.5, w.height() * 0.5)
        });

    commands.queue(move |world: &mut World| {
        let zoom = world
            .get_resource::<crate::ui::interaction::InteractionState>()
            .map_or(1.0, |s| s.zoom_level.max(MIN_SPAWN_ZOOM));
        let mut world_pan = Vec2::ZERO;
        let mut world_q =
            world.query_filtered::<&Node, With<crate::ui::editor::GraphEditorWorld>>();
        if let Some(node) = world_q.iter(world).next() {
            let lx = match node.left {
                Val::Px(v) => v,
                _ => 0.0,
            };
            let ty = match node.top {
                Val::Px(v) => v,
                _ => 0.0,
            };
            world_pan = Vec2::new(lx, ty);
        }
        let spawn_world_pos = screen_center / zoom - world_pan;

        if let Some(mut state) =
            world.get_resource_mut::<crate::ui::context_menu::ContextMenuState>()
        {
            state.is_open = !state.is_open;
            state.position = screen_center;
            state.world_position = spawn_world_pos;
            state.context = crate::ui::context_menu::MenuContext::Global;
            state.search_query.clear();
        }
    });
}

/// Toggles the Preset Library browser modal open/closed without stacking duplicate overlays.
fn handle_presets_menu(
    queries: &mut TopPanelQueries,
    commands: &mut Commands,
    overlay_cam_query: &Query<Entity, With<crate::ui::editor::OverlayCamera>>,
    existing_modals: &Query<Entity, With<crate::ui::library_browser::LibraryBrowserModal>>,
    children_query: &Query<&Children>,
    asset_server: Option<&Res<AssetServer>>,
) {
    let pressed = queries
        .presets_menu_btn
        .iter()
        .any(|i| i.is_changed() && *i == Interaction::Pressed);
    if !pressed {
        return;
    }
    close_file_menu(queries);

    let mut closed_existing = false;
    for modal_entity in existing_modals.iter() {
        crate::ui::library::commands_despawn_recursive(modal_entity, commands, children_query);
        closed_existing = true;
    }
    if closed_existing {
        return;
    }

    if let Some(overlay_cam) = overlay_cam_query.iter().next()
        && let Some(asset_server) = asset_server.as_ref()
    {
        crate::ui::library_browser::spawn_library_browser_modal(
            commands,
            asset_server,
            overlay_cam,
        );
    }
}

/// Closes menus when the user clicks outside both the menu and its toggle button.
fn close_menus_on_outside_click(queries: &mut TopPanelQueries) {
    fn any_pressed<'a>(mut it: impl Iterator<Item = &'a Interaction>) -> bool {
        it.any(|i| *i == Interaction::Pressed)
    }
    if any_pressed(queries.clear_query.iter())
        || any_pressed(queries.save_query.iter())
        || any_pressed(queries.collect_query.iter())
        || any_pressed(queries.load_query.iter())
        || any_pressed(queries.export_query.iter())
        || any_pressed(queries.undo_query.iter())
        || any_pressed(queries.redo_query.iter())
        || queries
            .add_module_btn
            .iter()
            .any(|i| *i == Interaction::Pressed)
    {
        return;
    }

    for (style_opt, btn_res) in [
        (
            queries.file_menu.iter_mut().next(),
            queries.file_menu_btn.single(),
        ),
        (
            queries.edit_menu.iter_mut().next(),
            queries.edit_menu_btn.single(),
        ),
    ] {
        if let (Some((mut style, menu_inter)), Ok(btn_inter)) = (style_opt, btn_res)
            && style.display == Display::Flex
            && !matches!(*menu_inter, Interaction::Pressed | Interaction::Hovered)
            && !matches!(*btn_inter, Interaction::Pressed | Interaction::Hovered)
        {
            style.display = Display::None;
        }
    }
}

/// Handles interactions with `TopPanel` transport, dropdown menu, and BPM controls.
pub fn handle_top_panel_interactions(mut params: TopPanelParams) {
    // File menu toggle (mutually exclusive with Edit menu)
    let file_btn_pressed = params
        .queries
        .file_menu_btn
        .iter()
        .any(|i| i.is_changed() && *i == Interaction::Pressed);
    if file_btn_pressed && let Some((mut style, _)) = params.queries.file_menu.iter_mut().next() {
        toggle_menu_display(&mut style);
        if style.display == Display::Flex
            && let Some((mut edit_style, _)) = params.queries.edit_menu.iter_mut().next()
        {
            edit_style.display = Display::None;
        }
    }

    let overlay_cam = params.overlay_cam_query.iter().next();
    handle_file_menu_items(
        &mut params.queries,
        &mut FileMenuContext {
            commands: &mut params.commands,
            overlay_cam,
            asset_server: params.asset_server.as_deref(),
            save_events: &mut params.save_events,
            collect_events: &mut params.collect_events,
            clear_events: &mut params.clear_events,
            export_events: &mut params.export_events,
            clear_confirm: &mut params.clear_confirm,
            time: &params.time,
        },
    );

    // Edit menu toggle (mutually exclusive with File menu)
    let edit_btn_pressed = params
        .queries
        .edit_menu_btn
        .iter()
        .any(|i| i.is_changed() && *i == Interaction::Pressed);
    if edit_btn_pressed && let Some((mut style, _)) = params.queries.edit_menu.iter_mut().next() {
        toggle_menu_display(&mut style);
        if style.display == Display::Flex
            && let Some((mut file_style, _)) = params.queries.file_menu.iter_mut().next()
        {
            file_style.display = Display::None;
        }
    }

    handle_transport_buttons(
        &params.queries,
        &mut params.transport,
        params.tonarack_state.as_deref_mut(),
    );
    handle_edit_menu_items(
        &mut params.queries,
        &mut params.undo_events,
        &mut params.redo_events,
    );
    handle_workspace_mode_buttons(&mut params.queries, &mut params.commands);
    handle_add_module_menu(
        &mut params.queries,
        &mut params.commands,
        &params.window_query,
    );
    handle_presets_menu(
        &mut params.queries,
        &mut params.commands,
        &params.overlay_cam_query,
        &params.existing_library_modal,
        &params.children_query,
        params.asset_server.as_ref(),
    );

    handle_bpm_drag_interaction(
        &mut params.queries,
        &params.window_query,
        &params.mouse_input,
        &mut BpmDragContext {
            active_drag: &mut params.active_drag,
            last_cursor_x: &mut params.last_cursor_x,
            transport: &mut params.transport,
            tonarack_state: params.tonarack_state.as_deref_mut(),
        },
    );

    if params.mouse_input.just_pressed(MouseButton::Left) {
        close_menus_on_outside_click(&mut params.queries);
    }
}
