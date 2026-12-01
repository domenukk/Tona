pub use audio_engine::modules::audio_clip::{AudioClipNode, AudioClipState};

const ICON_SVG_PATH: &str =
    "M3 6.5 H21 V17.5 H3 Z M5.5 12 L8 9 L10.5 15 L13.5 8.5 L16 14.5 L18.5 12";

crate::define_simple_module!(
    AudioClipModule,
    AudioClipNode,
    AudioClipState,
    "AudioClip",
    "Generator",
    "Audio Clip Node.\nPlays audio files with time-stretching.",
    ICON_SVG_PATH,
);
