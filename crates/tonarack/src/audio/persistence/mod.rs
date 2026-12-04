//! Audio graph persistence: save, load, export, and freeze operations.

pub mod events;
pub mod export;
pub mod export_codec;
pub mod flatten;
pub mod freeze;
pub mod load;
pub mod patch_bundle;
pub mod save;
pub mod tests;
pub mod user_library;

use bevy::prelude::*;
pub use events::*;
pub use export::*;
pub use export_codec::*;
pub use flatten::*;
pub use freeze::*;
pub use load::*;
pub use patch_bundle::*;
pub use save::*;
pub use user_library::*;

#[derive(Debug)]
/// Plugin for saving and loading the application state.
pub struct PersistencePlugin;

impl Plugin for PersistencePlugin {
    fn build(&self, app: &mut App) {
        let initial_user_library = UserPresetLibrary::load_from_storage();
        app.insert_resource(initial_user_library)
            .init_resource::<ActivePatchTitle>()
            .init_resource::<PersistenceStatusToast>()
            .add_message::<SaveGraphEvent>()
            .add_message::<SaveUserPresetEvent>()
            .add_message::<DeleteUserPresetEvent>()
            .add_message::<LoadGraphEvent>()
            .add_message::<ClearGraphEvent>()
            .add_message::<CollectAndSaveEvent>()
            .add_message::<crate::ui::keybindings::ActionEvent>()
            .add_systems(
                Update,
                (
                    (clear_graph_system, load_state_system).chain(),
                    save_state_system,
                    delete_user_preset_system,
                    keyboard_persistence_trigger,
                    export_system,
                    export_stems_system,
                    autosave_system,
                    handle_flatten_completion_system,
                    handle_freeze_track_completion_system,
                    collect_and_save_system,
                ),
            )
            .add_message::<ExportEvent>()
            .add_message::<ExportStemsEvent>()
            .add_observer(flatten_comp_handler)
            .add_observer(freeze_track_handler)
            .add_observer(handle_vut_export_request);

        #[cfg(target_arch = "wasm32")]
        app.init_resource::<LastWebExportCache>().add_systems(
            Update,
            (
                poll_web_patch_upload_system.before(load_state_system),
                poll_web_wav_downloads_system,
            ),
        );
    }
}

const DEFAULT_SELECTION_BOUNCE_SECS: f64 = 10.0;
const DEFAULT_EXPORT_BASENAME: &str = "tona_export";
#[cfg(any(target_arch = "wasm32", target_os = "android"))]
const DEFAULT_STEMS_DIRNAME: &str = "tona_stems";

fn handle_vut_export_request(
    trigger: On<vut_audio::widgets::export_dialog::ExportRequest>,
    backend: Option<Res<crate::audio::backend::AudioBackend>>,
    active_title: Option<Res<ActivePatchTitle>>,
    mut export_events: MessageWriter<ExportEvent>,
    mut export_stems_events: MessageWriter<ExportStemsEvent>,
) {
    let event = trigger.event();
    let format = match event.format.as_str() {
        "FLAC" => audio_engine::io::ExportFormat::Flac,
        "OGG" => audio_engine::io::ExportFormat::Ogg,
        "MP3" => audio_engine::io::ExportFormat::Mp3,
        _ => audio_engine::io::ExportFormat::Wav,
    };
    let dither_type = match event.dither.as_str() {
        "None" => audio_engine::io::DitherType::None,
        "NoiseShaping" => audio_engine::io::DitherType::NoiseShaping,
        _ => audio_engine::io::DitherType::Tpdf,
    };
    let bit_depth = match event.bit_depth.as_str() {
        "24-bit" => audio_engine::io::BitDepth::Pcm24,
        "32-bit" => audio_engine::io::BitDepth::Float32,
        _ => audio_engine::io::BitDepth::Pcm16,
    };
    let sample_rate = if event.sample_rate > 0 {
        Some(event.sample_rate)
    } else {
        backend.as_deref().and_then(|be| {
            let sr = be.live_sample_rate_hz();
            (sr.is_finite() && sr > 0.0).then_some(sr.round() as u32)
        })
    };
    let options = audio_engine::io::ExportOptions {
        format,
        bit_depth,
        dither_type,
        tail_length_seconds: f64::from(event.tail_length),
        start_seconds: 0.0,
        sample_rate,
    };
    let range = event
        .bounce_selection
        .then_some(0.0..DEFAULT_SELECTION_BOUNCE_SECS);
    let base_stem = active_title
        .as_deref()
        .map(|t| save::sanitize_download_stem(&t.0))
        .unwrap_or_else(|| DEFAULT_EXPORT_BASENAME.to_string());

    if event.stem_export {
        #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
        let Some(dir_path) = rfd::FileDialog::new()
            .pick_folder()
            .map(|p| p.to_string_lossy().to_string())
        else {
            return;
        };
        #[cfg(any(target_arch = "wasm32", target_os = "android"))]
        let dir_path = if base_stem.is_empty() {
            DEFAULT_STEMS_DIRNAME.to_string()
        } else {
            format!("{base_stem}_stems")
        };

        export_stems_events.write(ExportStemsEvent {
            dir_path,
            options,
            range,
        });
    } else {
        let (default_name, _mime) = export_codec::normalize_export_filename_and_mime(
            &base_stem,
            DEFAULT_EXPORT_BASENAME,
            format,
        );
        #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
        let Some(path) = rfd::FileDialog::new()
            .set_file_name(&default_name)
            .save_file()
            .map(|p| p.to_string_lossy().to_string())
        else {
            return;
        };
        #[cfg(any(target_arch = "wasm32", target_os = "android"))]
        let path = default_name;

        export_events.write(ExportEvent {
            path,
            options,
            range,
            spawn_cassette_parent: event.spawn_cassette_parent,
        });
    }
}
