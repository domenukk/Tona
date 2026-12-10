//! `md-tmpl` Quick Guide modal, direct numeric BPM editing, `Bar` rewind, `Fit Patch`, and `Import Patch`.

use bevy::{
    input::{ButtonState, keyboard::KeyboardInput},
    prelude::*,
    window::PrimaryWindow,
};
use md_tmpl::include_template;
use vut::Interaction;

use super::{BpmDisplay, BpmDisplayBox};
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
use crate::audio::persistence::LoadGraphEvent;
use crate::{
    audio::{
        backend::{AudioBackend, AudioCommand},
        music::Transport,
    },
    core::{data_model::GlobalSettings, state::TonaRackState},
    ui::{
        editor::{GraphEditorWorld, OverlayCamera},
        interaction::InteractionState,
        keybindings::NonBpmTextInputOrModalGuard,
        library::{commands_despawn_recursive, frame_graph_to_viewport},
        theme::{CableViewMode, WorkspaceThemeMode},
        widgets::documentation_modal::{DocumentationModal, spawn_documentation_modal},
    },
};

include_template!("prompts/quick_guide.tmpl.md");

pub use quick_guide::GuideInputProfile;

/// Top-bar button opening the interactive Quick Guide & Controls sheet (`?`).
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct HelpGuideButton;

/// Top-bar `Bar` counter button rewinding transport to `1.1` when clicked.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct TransportBeatRewindButton;

/// `Edit` menu entry fitting and centering the entire patch in the viewport (`Home`).
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct EditMenuItemFit;

/// `File` menu entry importing a `.json` patch file from disk (native or browser upload).
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct FileMenuItemImport;

/// State for direct click-to-type numeric BPM entry on `TopPanel`.
#[derive(Resource, Debug, Default)]
pub struct BpmDirectEditState {
    pub editing: bool,
    pub buffer: String,
    pub press_active: bool,
    pub press_dragged: bool,
    pub press_start_x: f32,
    pub last_click_secs: Option<f64>,
}

const QUICK_GUIDE_TITLE: &str = "Quick Guide & Controls";
const MIN_BPM: f32 = 20.0;
const MAX_BPM: f32 = 300.0;
const DEFAULT_BPM: f32 = 120.0;
const BPM_CLICK_SLOP_PX: f32 = 3.5;
const BPM_DOUBLE_CLICK_SECS: f64 = 0.32;
const BPM_MAX_DIGITS: usize = 6;
const BPM_EDIT_BORDER: Color = Color::srgb(0.95, 0.74, 0.34);

/// Renders the compile-time validated `quick_guide.tmpl.md` template for the live studio state.
#[must_use]
pub fn render_quick_guide_markdown(
    profile: GuideInputProfile,
    bpm: f32,
    theme: WorkspaceThemeMode,
    cables: CableViewMode,
) -> String {
    let bpm_str = format!("{bpm:.1}");
    let finish_label = match theme {
        WorkspaceThemeMode::Light => "Light Aluminum",
        WorkspaceThemeMode::Dark => "Dark Obsidian",
    };
    let cable_label = match cables {
        CableViewMode::Smart => "Smart",
        CableViewMode::Front => "Front",
        CableViewMode::Minimal => "Minimal",
    };
    match (quick_guide::Params {
        profile,
        bpm: bpm_str,
        finish_label: finish_label.to_string(),
        cable_label: cable_label.to_string(),
    })
    .render()
    {
        Ok(rendered) => rendered,
        Err(err) => {
            warn!("Failed rendering quick_guide.tmpl.md: {err}");
            String::new()
        }
    }
}

fn apply_new_bpm(
    bpm: f32,
    transport: &mut Transport,
    tonarack_state: Option<&mut TonaRackState>,
    backend: Option<&AudioBackend>,
) {
    let clamped = bpm.clamp(MIN_BPM, MAX_BPM);
    transport.bpm = clamped;
    if let Some(state) = tonarack_state {
        if let Some(settings) = state.get_global_mut::<GlobalSettings>() {
            settings.bpm = clamped;
        } else {
            state.insert_global(Box::new(GlobalSettings {
                bpm: clamped,
                ..Default::default()
            }));
        }
    }
    if let Some(be) = backend
        && let Err(err) = be
            .command_sender
            .send(AudioCommand::SetTransportTempo(clamped))
    {
        warn!("Failed sending SetTransportTempo({clamped}) to AudioBackend: {err:?}");
    }
}

type GuideBtnQueries<'w, 's> = (
    Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<HelpGuideButton>)>,
    Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<EditMenuItemFit>)>,
    Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<FileMenuItemImport>)>,
    Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<TransportBeatRewindButton>)>,
);

type ViewportFitQueries<'w, 's> = (
    Option<ResMut<'w, TonaRackState>>,
    Option<ResMut<'w, InteractionState>>,
    Query<'w, 's, &'static Window, With<PrimaryWindow>>,
    Query<'w, 's, &'static mut Node, With<GraphEditorWorld>>,
);

type DocModalQueries<'w, 's> = (
    Query<'w, 's, Entity, With<DocumentationModal>>,
    Query<'w, 's, &'static Children>,
    Query<'w, 's, Entity, With<OverlayCamera>>,
);

type BpmEditQueries<'w, 's> = (
    ResMut<'w, BpmDirectEditState>,
    ResMut<'w, Transport>,
    Option<ResMut<'w, crate::audio::music::TransportSyncBridge>>,
    Option<Res<'w, AudioBackend>>,
    Option<Res<'w, Time>>,
    Option<Res<'w, ButtonInput<MouseButton>>>,
    MessageReader<'w, 's, KeyboardInput>,
    Query<'w, 's, (&'static Interaction, &'static mut Text), With<BpmDisplay>>,
    Query<'w, 's, &'static mut BorderColor, With<BpmDisplayBox>>,
);

type GuideModeRefs<'w> = (
    Option<Res<'w, WorkspaceThemeMode>>,
    Option<Res<'w, CableViewMode>>,
    Option<Res<'w, Touches>>,
);

struct BpmEditTargetCtx<'a> {
    transport: &'a mut Transport,
    tonarack_state: Option<&'a mut TonaRackState>,
    backend: Option<&'a AudioBackend>,
}

fn parse_finite_bpm(raw: &str) -> Option<f32> {
    match raw.trim().parse::<f32>() {
        Ok(parsed) if parsed.is_finite() => Some(parsed),
        Ok(_) => None,
        Err(err) => {
            trace!("Ignored incomplete or non-numeric BPM edit '{raw}': {err}");
            None
        }
    }
}

fn handle_bpm_direct_edit(
    bpm_edit: &mut BpmDirectEditState,
    ctx: &mut BpmEditTargetCtx<'_>,
    (now_secs, cursor_x, left_pressed, left_just_pressed): (f64, Option<f32>, bool, bool),
    key_events: &mut MessageReader<'_, '_, KeyboardInput>,
    bpm_q: &mut Query<(&Interaction, &mut Text), With<BpmDisplay>>,
    box_q: &mut Query<&mut BorderColor, With<BpmDisplayBox>>,
    oled_border: Color,
) -> (bool, bool) {
    let any_hovered_or_pressed = bpm_q
        .iter()
        .any(|(i, _)| matches!(*i, Interaction::Pressed | Interaction::Hovered));
    let any_pressed = bpm_q.iter().any(|(i, _)| *i == Interaction::Pressed);

    if any_pressed && !bpm_edit.press_active {
        bpm_edit.press_active = true;
        bpm_edit.press_dragged = false;
        bpm_edit.press_start_x = cursor_x.unwrap_or(0.0);
    } else if bpm_edit.press_active {
        if let Some(cx) = cursor_x
            && (cx - bpm_edit.press_start_x).abs() >= BPM_CLICK_SLOP_PX
        {
            bpm_edit.press_dragged = true;
        }
        if !left_pressed && !any_pressed {
            let was_click = !bpm_edit.press_dragged;
            bpm_edit.press_active = false;
            if was_click {
                if bpm_edit.last_click_secs.is_some_and(|prev| {
                    (now_secs - prev) >= 0.0 && (now_secs - prev) <= BPM_DOUBLE_CLICK_SECS
                }) {
                    bpm_edit.last_click_secs = None;
                    bpm_edit.editing = false;
                    bpm_edit.buffer.clear();
                    apply_new_bpm(
                        DEFAULT_BPM,
                        ctx.transport,
                        ctx.tonarack_state.as_deref_mut(),
                        ctx.backend,
                    );
                } else {
                    bpm_edit.last_click_secs = Some(now_secs);
                    bpm_edit.editing = true;
                    bpm_edit.buffer.clear();
                }
                sync_bpm_edit_visuals(bpm_edit, ctx.transport.bpm, bpm_q, box_q, oled_border);
                key_events.clear();
                return (false, false);
            }
        }
    }

    if bpm_edit.editing && left_just_pressed && !any_hovered_or_pressed {
        if let Some(parsed) = parse_finite_bpm(&bpm_edit.buffer) {
            apply_new_bpm(
                parsed,
                ctx.transport,
                ctx.tonarack_state.as_deref_mut(),
                ctx.backend,
            );
        }
        bpm_edit.editing = false;
        bpm_edit.buffer.clear();
        sync_bpm_edit_visuals(bpm_edit, ctx.transport.bpm, bpm_q, box_q, oled_border);
        key_events.clear();
        return (false, false);
    }

    if !bpm_edit.editing {
        let mut question_char = false;
        for ev in key_events.read() {
            if ev.state == ButtonState::Pressed
                && matches!(&ev.logical_key, bevy::input::keyboard::Key::Character(s) if s.as_str() == "?")
            {
                question_char = true;
            }
        }
        return (false, question_char);
    }

    let mut committed: Option<f32> = None;
    let mut cancelled = false;
    let mut escaped = false;
    for ev in key_events.read() {
        if ev.state != ButtonState::Pressed {
            continue;
        }
        match ev.key_code {
            KeyCode::Enter | KeyCode::NumpadEnter => {
                if let Some(parsed) = parse_finite_bpm(&bpm_edit.buffer) {
                    committed = Some(parsed);
                }
                cancelled = true;
            }
            KeyCode::Escape => {
                cancelled = true;
                escaped = true;
            }
            KeyCode::Backspace => {
                bpm_edit.buffer.pop();
            }
            _ => {
                let ch_opt = match &ev.logical_key {
                    bevy::input::keyboard::Key::Character(s) => s.chars().next(),
                    _ => None,
                };
                if let Some(ch) = ch_opt
                    && bpm_edit.buffer.len() < BPM_MAX_DIGITS
                    && (ch.is_ascii_digit() || (ch == '.' && !bpm_edit.buffer.contains('.')))
                {
                    bpm_edit.buffer.push(ch);
                }
            }
        }
    }
    if let Some(val) = committed {
        apply_new_bpm(
            val,
            ctx.transport,
            ctx.tonarack_state.as_deref_mut(),
            ctx.backend,
        );
    }
    if cancelled {
        bpm_edit.editing = false;
        bpm_edit.buffer.clear();
    }
    sync_bpm_edit_visuals(bpm_edit, ctx.transport.bpm, bpm_q, box_q, oled_border);
    (escaped, false)
}

fn sync_bpm_edit_visuals(
    bpm_edit: &BpmDirectEditState,
    current_bpm: f32,
    bpm_q: &mut Query<(&Interaction, &mut Text), With<BpmDisplay>>,
    box_q: &mut Query<&mut BorderColor, With<BpmDisplayBox>>,
    oled_border: Color,
) {
    let border_col = if bpm_edit.editing {
        BPM_EDIT_BORDER
    } else {
        oled_border
    };
    let target_border = BorderColor::from(border_col);
    for mut bc in &mut *box_q {
        if *bc != target_border {
            *bc = target_border;
        }
    }
    let display_str = if bpm_edit.editing {
        if bpm_edit.buffer.is_empty() {
            format!("{current_bpm:.0}|")
        } else {
            format!("{}|", bpm_edit.buffer)
        }
    } else {
        format!("{current_bpm:.1}")
    };
    for (_, mut txt) in &mut *bpm_q {
        if txt.0 != display_str {
            txt.0.clone_from(&display_str);
        }
    }
}

type GuideInputAndGuard<'w, 's> = (
    Option<Res<'w, ButtonInput<KeyCode>>>,
    Option<Res<'w, AssetServer>>,
    NonBpmTextInputOrModalGuard<'w, 's>,
    Option<ResMut<'w, crate::ui::keybindings::EscapeKeyLatch>>,
    GuideModeRefs<'w>,
);

/// Handles `Guide` (`?` via `md-tmpl`), `Bar` rewind, direct BPM numeric entry, `Fit Patch` (`Home`), and `Import...`.
pub fn handle_top_panel_guide_and_utility_actions(
    mut commands: Commands,
    (guide_btn_q, fit_btn_q, import_btn_q, rewind_btn_q): GuideBtnQueries,
    (keyboard, asset_server, guard, mut escape_latch, (theme_mode, cable_mode, touches)): GuideInputAndGuard,
    (doc_modal_q, children_q, overlay_cam_q): DocModalQueries,
    (mut tonarack_state, mut interaction_state, window_q, mut world_style_q): ViewportFitQueries,
    (
        mut bpm_edit,
        mut transport,
        mut sync_bridge,
        backend,
        time,
        mouse_btn,
        mut key_events,
        mut bpm_q,
        mut box_q,
    ): BpmEditQueries,
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))] mut load_events: MessageWriter<
        LoadGraphEvent,
    >,
    #[cfg(target_arch = "wasm32")] web_sender: Option<
        Res<crate::ui::file_dialog_web::WebFileSender>,
    >,
) {
    let primary_win = window_q.iter().next();
    let now_secs = time.as_deref().map_or(0.0, Time::elapsed_secs_f64);
    let cursor_x = primary_win.and_then(Window::cursor_position).map(|p| p.x);
    let left_pressed = mouse_btn
        .as_deref()
        .is_some_and(|m| m.pressed(MouseButton::Left))
        || touches
            .as_deref()
            .is_some_and(|t| t.iter().next().is_some());
    let left_just_pressed = mouse_btn
        .as_deref()
        .is_some_and(|m| m.just_pressed(MouseButton::Left))
        || touches.as_deref().is_some_and(Touches::any_just_pressed);

    let active_theme = WorkspaceThemeMode::resolve(theme_mode.as_deref());
    let oled_border = active_theme.palette().oled_border;
    let (bpm_escaped, question_char_pressed) = handle_bpm_direct_edit(
        &mut bpm_edit,
        &mut BpmEditTargetCtx {
            transport: &mut transport,
            tonarack_state: tonarack_state.as_deref_mut(),
            backend: backend.as_deref(),
        },
        (now_secs, cursor_x, left_pressed, left_just_pressed),
        &mut key_events,
        &mut bpm_q,
        &mut box_q,
        oled_border,
    );
    if !bpm_edit.editing {
        let target_border = BorderColor::from(oled_border);
        for mut bc in &mut box_q {
            if *bc != target_border {
                *bc = target_border;
            }
        }
    }
    if bpm_escaped && let Some(ref mut latch) = escape_latch {
        latch.consume();
    }

    if rewind_btn_q.iter().any(|i| *i == Interaction::Pressed) {
        if let Some(ref mut bridge) = sync_bridge {
            bridge.request_seek_to_beat(&mut transport, 0.0);
        } else {
            transport.position_beats = 0.0;
            transport.position_samples = 0;
            transport.current_step = 0;
        }
    }

    let shortcut_allowed = !guard.is_blocking_shortcuts() && !bpm_edit.editing;
    let shift_slash = shortcut_allowed
        && (question_char_pressed
            || keyboard.as_deref().is_some_and(|kb| {
                kb.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight])
                    && kb.just_pressed(KeyCode::Slash)
            }));
    let guide_clicked = guide_btn_q.iter().any(|i| *i == Interaction::Pressed);
    if guide_clicked || shift_slash {
        commands.queue(super::close_top_panel_dropdowns);
        if !doc_modal_q.is_empty() {
            for ent in &doc_modal_q {
                commands_despawn_recursive(ent, &mut commands, &children_q);
            }
        } else if let (Some(assets), Some(cam)) =
            (asset_server.as_deref(), overlay_cam_q.iter().next())
        {
            commands.queue(super::close_other_modals_world);
            let is_touch_profile = primary_win.is_some_and(|w| w.width() < 960.0)
                || touches
                    .as_deref()
                    .is_some_and(|t| t.iter().next().is_some());
            let profile = if is_touch_profile {
                GuideInputProfile::Touch
            } else {
                GuideInputProfile::Desktop
            };
            let md = render_quick_guide_markdown(
                profile,
                transport.bpm,
                WorkspaceThemeMode::resolve(theme_mode.as_deref()),
                CableViewMode::resolve(cable_mode.as_deref()),
            );
            spawn_documentation_modal(&mut commands, assets, QUICK_GUIDE_TITLE, &md, cam);
        }
    }

    let home_pressed = shortcut_allowed
        && keyboard
            .as_deref()
            .is_some_and(|kb| kb.just_pressed(KeyCode::Home));
    let fit_clicked = fit_btn_q.iter().any(|i| *i == Interaction::Pressed);
    if (fit_clicked || home_pressed)
        && let Some(state) = tonarack_state.as_deref()
    {
        commands.queue(super::close_top_panel_dropdowns);
        if let (Some(bounds), Some(window)) = (
            crate::ui::library::calculate_graph_bounds(state),
            primary_win,
        ) {
            frame_graph_to_viewport(bounds, window, &mut interaction_state, &mut world_style_q);
        }
    }

    if import_btn_q.iter().any(|i| *i == Interaction::Pressed) {
        commands.queue(super::close_top_panel_dropdowns);
        #[cfg(target_arch = "wasm32")]
        {
            crate::audio::persistence::spawn_web_patch_upload_dialog(
                &mut commands,
                web_sender.as_deref(),
            );
        }
        #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
        {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("Tona Patch", &["json", "zip"])
                .set_title("Import Patch")
                .pick_file()
            {
                load_events.write(LoadGraphEvent(Some(path.to_string_lossy().to_string())));
            }
        }
        #[cfg(target_os = "android")]
        if let (Some(assets), Some(cam)) = (asset_server.as_deref(), overlay_cam_q.iter().next()) {
            crate::ui::library_browser::spawn_library_browser_modal_with_filter(
                &mut commands,
                assets,
                cam,
                crate::ui::library_browser::PresetCategoryFilter::Saved,
            );
        }
    }
}
