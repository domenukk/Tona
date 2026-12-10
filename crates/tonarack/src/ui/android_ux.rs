//! Native mobile safe-area insets, Android system Back handling, IME soft-keyboard bridge,
//! and background/foreground audio lifecycle management.

use bevy::prelude::*;
#[cfg(target_os = "android")]
use bevy::window::PrimaryWindow;

/// Logical-dp display-cutout and system-gesture safe-area insets applied to floating HUD panels.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq)]
pub struct MobileSafeInsets {
    /// Left display-cutout / gesture safe inset in logical dp.
    pub left_dp: f32,
    /// Top camera punch-hole / status-bar safe inset in logical dp.
    pub top_dp: f32,
    /// Right display-cutout / gesture safe inset in logical dp.
    pub right_dp: f32,
    /// Bottom gesture-bar / cutout safe inset in logical dp.
    pub bottom_dp: f32,
}

impl MobileSafeInsets {
    /// Returns the largest horizontal inset (`left_dp.max(right_dp)`).
    #[must_use]
    pub const fn max_horiz_dp(&self) -> f32 {
        self.left_dp.max(self.right_dp)
    }
}

/// Environment variable pointing to the app-private extracted samples directory on Android.
pub const USER_SAMPLES_DIR_ENV: &str = "TONARACK_USER_SAMPLES_DIR";

#[cfg(target_os = "android")]
const SAFE_INSETS_FILE_ENV: &str = "TONARACK_ANDROID_SAFE_INSETS_FILE";
#[cfg(target_os = "android")]
const INSETS_POLL_INTERVAL_SECS: f32 = 0.25;
#[cfg(any(target_os = "android", test))]
const MAX_REASONABLE_INSET_DP: f32 = 96.0;
#[cfg(target_os = "android")]
const INSET_EPSILON_DP: f32 = 0.25;

/// Parses one comma-separated floating-point field from the Android insets payload.
#[cfg(any(target_os = "android", test))]
fn parse_insets_f32(part: Option<&str>, field_name: &str) -> Option<f32> {
    let token = part?.trim();
    match token.parse::<f32>() {
        Ok(value) => Some(value),
        Err(err) => {
            bevy::log::warn!(
                "Ignoring malformed Android safe-insets field `{field_name}` (`{token}`): {err}"
            );
            None
        }
    }
}

/// Parses `"left_px,top_px,right_px,bottom_px,density"` written by `MainActivity.kt`.
#[cfg(any(target_os = "android", test))]
#[must_use]
pub fn parse_safe_insets_payload(raw: &str, window_scale_factor: f32) -> Option<MobileSafeInsets> {
    let mut parts = raw.trim().split(',');
    let left_px = parse_insets_f32(parts.next(), "left_px")?;
    let top_px = parse_insets_f32(parts.next(), "top_px")?;
    let right_px = parse_insets_f32(parts.next(), "right_px")?;
    let bottom_px = parse_insets_f32(parts.next(), "bottom_px")?;
    let file_density = parse_insets_f32(parts.next(), "density").unwrap_or(1.0);
    let scale = if window_scale_factor.is_finite() && window_scale_factor > 0.1 {
        window_scale_factor
    } else if file_density.is_finite() && file_density > 0.1 {
        file_density
    } else {
        1.0
    };
    let to_dp = |px: f32| {
        if px.is_finite() && px > 0.0 {
            (px / scale).clamp(0.0, MAX_REASONABLE_INSET_DP)
        } else {
            0.0
        }
    };
    Some(MobileSafeInsets {
        left_dp: to_dp(left_px),
        top_dp: to_dp(top_px),
        right_dp: to_dp(right_px),
        bottom_dp: to_dp(bottom_px),
    })
}

/// Polls display-cutout safe-area insets reported by `MainActivity.kt` across rotations and folds.
#[cfg(target_os = "android")]
pub fn poll_android_safe_insets(
    time: Res<Time>,
    window_q: Query<&Window, With<PrimaryWindow>>,
    mut insets: ResMut<MobileSafeInsets>,
    mut elapsed: Local<f32>,
    mut initialized: Local<bool>,
) {
    *elapsed += time.delta_secs();
    if *initialized && *elapsed < INSETS_POLL_INTERVAL_SECS {
        return;
    }
    *elapsed = 0.0;
    let Some(path_os) = std::env::var_os(SAFE_INSETS_FILE_ENV) else {
        return;
    };
    let path = std::path::PathBuf::from(path_os);
    if !path.exists() {
        return;
    }
    let raw = match std::fs::read_to_string(&path) {
        Ok(s) => s,
        Err(err) => {
            trace!("Safe insets read deferred: {err}");
            return;
        }
    };
    let win_scale = window_q
        .iter()
        .next()
        .map_or(0.0, bevy::window::Window::scale_factor);
    let Some(next) = parse_safe_insets_payload(&raw, win_scale) else {
        return;
    };
    *initialized = true;
    let changed = (next.left_dp - insets.left_dp).abs() > INSET_EPSILON_DP
        || (next.top_dp - insets.top_dp).abs() > INSET_EPSILON_DP
        || (next.right_dp - insets.right_dp).abs() > INSET_EPSILON_DP
        || (next.bottom_dp - insets.bottom_dp).abs() > INSET_EPSILON_DP;
    if changed {
        info!(
            "Updated mobile safe insets (dp): L={:.1} T={:.1} R={:.1} B={:.1}",
            next.left_dp, next.top_dp, next.right_dp, next.bottom_dp
        );
        *insets = next;
    }
}

#[cfg(all(target_os = "android", feature = "std"))]
type BackDismissModalQueries<'w, 's> = (
    Query<'w, 's, Entity, With<crate::ui::widgets::documentation_modal::DocumentationModal>>,
    Query<'w, 's, Entity, With<crate::ui::library_browser::LibraryBrowserModal>>,
    Query<'w, 's, Entity, With<crate::ui::widgets::file_selector::FileSelectorModal>>,
    Query<'w, 's, Entity, With<crate::ui::top_panel::ExportSettingsModal>>,
    Query<'w, 's, &'static Children>,
);

#[cfg(all(target_os = "android", not(feature = "std")))]
type BackDismissModalQueries<'w, 's> = (
    Query<'w, 's, Entity, With<crate::ui::widgets::documentation_modal::DocumentationModal>>,
    Query<'w, 's, Entity, With<crate::ui::library_browser::LibraryBrowserModal>>,
    Query<'w, 's, Entity, With<crate::ui::widgets::file_selector::FileSelectorModal>>,
    Query<'w, 's, &'static Children>,
);

#[cfg(target_os = "android")]
type BackDismissPanelQueries<'w, 's> = (
    Query<
        'w,
        's,
        &'static mut Node,
        (
            Or<(
                With<crate::ui::top_panel::FileMenu>,
                With<crate::ui::top_panel::EditMenu>,
            )>,
            Without<crate::ui::file_browser::FileBrowserPanel>,
        ),
    >,
    Query<'w, 's, &'static mut Node, With<crate::ui::file_browser::FileBrowserPanel>>,
    Query<'w, 's, &'static mut Visibility, With<crate::ui::widgets::keyboard::VirtualKeyboardRoot>>,
);

/// Handles Android system Back gesture/button by dismissing open modals, menus, drawers, or
/// the virtual keyboard layer-by-layer instead of abruptly exiting the synth session.
#[cfg(target_os = "android")]
pub fn handle_android_back_navigation(
    mut commands: Commands,
    mut key_events: MessageReader<bevy::input::keyboard::KeyboardInput>,
    #[cfg(feature = "std")]
    (doc_q, lib_q, file_sel_q, export_q, children_q): BackDismissModalQueries,
    #[cfg(not(feature = "std"))] (doc_q, lib_q, file_sel_q, children_q): BackDismissModalQueries,
    (mut dropdown_q, mut fb_q, mut kb_q): BackDismissPanelQueries,
    mut cm_state: Option<ResMut<crate::ui::context_menu::ContextMenuState>>,
    mut bpm_edit: Option<ResMut<crate::ui::top_panel::BpmDirectEditState>>,
) {
    use bevy::input::{ButtonState, keyboard::Key};

    let back_pressed = key_events.read().any(|ev| {
        ev.state == ButtonState::Pressed
            && (ev.key_code == KeyCode::BrowserBack
                || matches!(ev.logical_key, Key::GoBack | Key::BrowserBack))
    });
    if !back_pressed {
        return;
    }

    if !file_sel_q.is_empty() {
        for e in &file_sel_q {
            crate::ui::library::commands_despawn_recursive(e, &mut commands, &children_q);
        }
        return;
    }
    #[cfg(feature = "std")]
    if !export_q.is_empty() {
        for e in &export_q {
            crate::ui::library::commands_despawn_recursive(e, &mut commands, &children_q);
        }
        return;
    }
    if !doc_q.is_empty() {
        for e in &doc_q {
            crate::ui::library::commands_despawn_recursive(e, &mut commands, &children_q);
        }
        return;
    }
    if !lib_q.is_empty() {
        for e in &lib_q {
            crate::ui::library::commands_despawn_recursive(e, &mut commands, &children_q);
        }
        return;
    }
    if let Some(ref mut cm) = cm_state
        && cm.is_open
    {
        cm.is_open = false;
        cm.search_query.clear();
        return;
    }
    if let Some(ref mut bpm) = bpm_edit
        && bpm.editing
    {
        bpm.editing = false;
        bpm.buffer.clear();
        return;
    }
    let mut closed_dropdown = false;
    for mut node in &mut dropdown_q {
        if node.display != Display::None {
            node.display = Display::None;
            closed_dropdown = true;
        }
    }
    if closed_dropdown {
        return;
    }
    for mut fb_node in &mut fb_q {
        if fb_node.display != Display::None {
            fb_node.display = Display::None;
            return;
        }
    }
    for mut vis in &mut kb_q {
        if *vis == Visibility::Visible {
            *vis = Visibility::Hidden;
            return;
        }
    }
}

/// Bridges Android soft keyboard (`InputMethodManager` + `Ime::Commit`) to Tona search and BPM inputs.
#[cfg(target_os = "android")]
pub fn sync_android_soft_keyboard(
    mut window_q: Query<&mut Window, With<PrimaryWindow>>,
    mut ime_events: MessageReader<bevy::window::Ime>,
    mut cm_state: Option<ResMut<crate::ui::context_menu::ContextMenuState>>,
    mut lib_q: Query<
        (
            &mut crate::ui::library_browser::LibrarySearchQuery,
            &crate::ui::library_browser::LibrarySearchFocus,
        ),
        With<crate::ui::library_browser::LibraryBrowserModal>,
    >,
    mut bpm_edit: Option<ResMut<crate::ui::top_panel::BpmDirectEditState>>,
    focus_mgr: Option<Res<vut::FocusManager>>,
    mut text_inputs: Query<&mut vut::TextInputState>,
    mut was_visible: Local<bool>,
) {
    let lib_focused = lib_q.iter().any(|(_, f)| f.0);
    let cm_focused = cm_state.as_deref().is_some_and(|cm| {
        cm.is_open
            && matches!(
                cm.context,
                crate::ui::context_menu::MenuContext::Global
                    | crate::ui::context_menu::MenuContext::ReplaceSelected { .. }
            )
    });
    let bpm_focused = bpm_edit.as_deref().is_some_and(|b| b.editing);
    let vut_focused = focus_mgr
        .as_deref()
        .and_then(|fm| fm.focused_entity)
        .filter(|&e| text_inputs.contains(e));
    let want_visible = lib_focused || cm_focused || bpm_focused || vut_focused.is_some();

    if want_visible != *was_visible {
        *was_visible = want_visible;
        for mut win in &mut window_q {
            win.ime_enabled = want_visible;
        }
        request_android_soft_input(want_visible);
    }

    for ev in ime_events.read() {
        let bevy::window::Ime::Commit { value, .. } = ev else {
            continue;
        };
        if value.is_empty() {
            continue;
        }
        if lib_focused {
            for (mut q, f) in &mut lib_q {
                if f.0 {
                    for c in value.chars().filter(|c| !c.is_control()) {
                        q.0.push(c);
                    }
                }
            }
        } else if bpm_focused {
            if let Some(ref mut b) = bpm_edit {
                for c in value.chars() {
                    if c.is_ascii_digit() || (c == '.' && !b.buffer.contains('.')) {
                        b.buffer.push(c);
                    }
                }
            }
        } else if let Some(ent) = vut_focused {
            if let Ok(mut state) = text_inputs.get_mut(ent) {
                for c in value.chars().filter(|c| !c.is_control()) {
                    state.value.push(c);
                }
            }
        } else if cm_focused && let Some(ref mut cm) = cm_state {
            for c in value.chars().filter(|c| !c.is_control()) {
                cm.search_query.push(c);
            }
        }
    }
}

#[cfg(target_os = "android")]
fn request_android_soft_input(visible: bool) {
    let ctx = ndk_context::android_context();
    let vm_ptr = ctx.vm().cast::<jni::sys::JavaVM>();
    let activity_ptr: jni::sys::jobject = ctx.context().cast();
    if vm_ptr.is_null() || activity_ptr.is_null() {
        return;
    }
    // SAFETY: `ndk_context::android_context()` returns the live process `JavaVM*` and
    // `MainActivity` global jobject initialized by `android-activity` prior to `bevy_main`.
    let vm = unsafe { jni::JavaVM::from_raw(vm_ptr) };
    let result: Result<(), jni::errors::Error> = vm.attach_current_thread(|env| {
        // SAFETY: `activity_ptr` is a live global reference borrowed from `ndk_context`;
        // calling `into_raw()` at the end prevents dropping the global reference.
        let activity = unsafe { jni::objects::JObject::from_raw(env, activity_ptr) };
        let cls_res = env.get_object_class(&activity);
        let returned_ptr = activity.into_raw();
        debug_assert_eq!(returned_ptr, activity_ptr);
        let cls = cls_res?;
        let arg = jni::objects::JValue::Bool(visible);
        env.call_static_method(
            cls,
            jni::jni_str!("setSoftInputVisible"),
            jni::jni_sig!("(Z)V"),
            &[arg],
        )?;
        Ok(())
    });
    if let Err(err) = result {
        debug!("Android soft input toggle ({visible}) failed: {err}");
    }
}

/// Pauses the hardware AAudio stream when Android backgrounds the app (and finalizes any live WAV
/// recording) so Tona never drains battery or plays while locked, resuming seamlessly on return.
#[cfg(target_os = "android")]
pub(crate) fn handle_android_app_lifecycle(
    mut lifecycle_events: MessageReader<bevy::window::AppLifecycle>,
    mut transport: Option<ResMut<crate::audio::music::Transport>>,
    mut audio_ctx: Option<NonSendMut<crate::audio::backend::AudioContextWrapper>>,
    mut was_playing_before_suspend: Local<bool>,
) {
    for ev in lifecycle_events.read() {
        match ev {
            bevy::window::AppLifecycle::WillSuspend | bevy::window::AppLifecycle::Suspended => {
                if let Some(ref mut tp) = transport
                    && tp.is_playing
                {
                    *was_playing_before_suspend = true;
                    tp.is_playing = false;
                    info!("Android app suspended: paused synth transport");
                }
                if let Some(ref mut ctx) = audio_ctx {
                    ctx.suspend_for_background();
                }
            }
            bevy::window::AppLifecycle::WillResume | bevy::window::AppLifecycle::Running => {
                if let Some(ref mut ctx) = audio_ctx {
                    ctx.resume_from_background();
                }
                if *was_playing_before_suspend && let Some(ref mut tp) = transport {
                    *was_playing_before_suspend = false;
                    tp.is_playing = true;
                    info!("Android app resumed: restored synth transport");
                }
            }
            bevy::window::AppLifecycle::Idle => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_safe_insets_payload_converts_px_to_logical_dp_and_clamps() {
        let parsed = parse_safe_insets_payload("0,136,0,63,2.625", 2.625).expect("valid payload");
        assert!((parsed.left_dp - 0.0).abs() < 1e-3);
        assert!((parsed.top_dp - 136.0 / 2.625).abs() < 1e-2);
        assert!((parsed.bottom_dp - 63.0 / 2.625).abs() < 1e-2);

        let landscape =
            parse_safe_insets_payload("136,0,0,42,2.625", 0.0).expect("fallback to file density");
        assert!((landscape.left_dp - 136.0 / 2.625).abs() < 1e-2);
        assert!(parse_safe_insets_payload("corrupt", 2.0).is_none());
    }
}
