//! Tests for individual audio engine modules (synths, effects, utilities).

#[cfg(all(feature = "std", feature = "time-stretch"))]
pub mod additive;
#[cfg(any(feature = "all_modules", feature = "aot-exports"))]
pub mod amplifier;
#[cfg(feature = "all_modules")]
pub mod arpeggiator;
mod arranger;
#[cfg(feature = "all_modules")]
pub mod arranger_clock;
#[cfg(feature = "time-stretch")]
pub mod audio_clip;
#[cfg(feature = "all_modules")]
pub mod audio_in;
#[cfg(feature = "all_modules")]
pub mod chorus;
mod clip_launcher;
pub mod cluster;
pub mod compressor;
#[cfg(feature = "all_modules")]
pub mod convolution;
pub mod convolution_reverb;
#[cfg(feature = "all_modules")]
pub mod cv_out;
#[cfg(feature = "all_modules")]
pub mod de_esser;
#[cfg(any(feature = "all_modules", feature = "aot-exports"))]
pub mod delay;
#[cfg(all(feature = "std", feature = "all_modules"))]
pub mod disk_writer;
pub mod distortion;
pub mod dj_eq;
pub mod dj_era_match;
#[cfg(feature = "all_modules")]
pub mod dj_filter;
pub mod dj_freeze;
#[cfg(feature = "all_modules")]
pub mod dj_stems;
pub mod dj_timecode;
#[cfg(feature = "fundsp-drums")]
pub mod drum_machine;
#[cfg(feature = "all_modules")]
pub mod effects;
#[cfg(feature = "all_modules")]
pub mod envelope;
pub mod envelope_follower;
pub mod eq;
#[cfg(feature = "all_modules")]
pub mod euclidean;
#[cfg(feature = "all_modules")]
pub mod flanger;
#[cfg(feature = "all_modules")]
pub mod fm_synth;
#[cfg(feature = "all_modules")]
pub mod frozen_track;
pub mod granular;
#[cfg(feature = "all_modules")]
pub mod groove;
pub mod howler;
pub mod ladder_filter;
#[cfg(any(feature = "all_modules", feature = "aot-exports"))]
pub mod lfo;
pub mod limiter;
pub mod link_sync;
pub mod live_looper;
#[cfg(all(feature = "super-nodes", feature = "all_modules"))]
mod master_bus;
#[cfg(feature = "all_modules")]
pub mod metering;
#[cfg(feature = "all_modules")]
pub mod midi_cc;
#[cfg(feature = "all_modules")]
pub mod midi_output;
mod mixer;
#[cfg(feature = "all_modules")]
pub mod mod_effect;
#[cfg(feature = "all_modules")]
pub mod mult;
#[cfg(feature = "all_modules")]
pub mod nitro;
#[cfg(feature = "all_modules")]
pub mod noise;
pub mod noise_gate;
#[cfg(any(feature = "all_modules", feature = "aot-exports"))]
pub mod oscillator;
#[cfg(feature = "all_modules")]
pub mod output;
#[cfg(feature = "all_modules")]
pub mod oversample;
pub mod performance_fx;
pub mod phaser;
#[cfg(feature = "all_modules")]
pub mod pitch_lock;
#[cfg(feature = "all_modules")]
pub mod pitch_shifter;
pub mod poly_synth;
#[cfg(feature = "all_modules")]
pub mod punch;
#[cfg(feature = "all_modules")]
pub mod random;
#[cfg(feature = "all_modules")]
pub mod resonator;
pub mod reverb;
pub mod ring_modulator;
#[cfg(feature = "super-nodes")]
pub mod sampler;
#[cfg(feature = "super-nodes")]
pub mod sampler_recording_test;
pub mod sequencer;
pub mod sequencer_automation_test;
#[cfg(feature = "all_modules")]
pub mod spatial;
#[cfg(feature = "all_modules")]
pub mod spectral;
pub mod stereo_imager;
#[cfg(feature = "all_modules")]
pub mod tape_effect;
pub mod test_tone;
#[cfg(feature = "all_modules")]
mod timeline;
#[cfg(feature = "all_modules")]
pub mod track_bus;
pub mod transient_shaper;
#[cfg(feature = "all_modules")]
pub mod tuning;
#[cfg(feature = "all_modules")]
pub mod visualizer;
#[cfg(feature = "all_modules")]
pub mod vocoder;
#[cfg(all(feature = "vst3", feature = "all_modules"))]
pub mod vst3;
#[cfg(all(feature = "wasmtime", feature = "all_modules"))]
pub mod wasm_dsp;
#[cfg(feature = "all_modules")]
pub mod wavefield_synthesis;
#[cfg(feature = "all_modules")]
pub mod waveguide;
pub mod wavetable;

#[cfg(all(feature = "std", feature = "all_modules", not(target_arch = "wasm32")))]
pub mod au;
pub mod auto_pan;
pub mod bitcrusher;
pub mod dj_deck;
pub mod dj_remix_deck;
pub mod expression_map_node;
pub mod grain_delay;
#[cfg(all(feature = "std", feature = "all_modules"))]
pub mod lv2;
pub mod macro_rack_processor;
pub mod multiband_compressor;
pub mod overdrive;
pub mod ping_pong_delay;
pub mod sallen_key;
pub mod shimmer;
pub mod tonalang;
pub mod tremolo;
pub mod wavefolder;
pub mod zdf_filter;

#[cfg(all(
    feature = "cxx",
    feature = "all_modules",
    not(any(target_arch = "wasm32", target_os = "none"))
))]
pub mod ara;
pub mod audio_mod_matrix;
#[cfg(feature = "all_modules")]
pub mod audio_to_midi;
pub mod chordifier;
#[cfg(all(feature = "std", feature = "all_modules", not(target_arch = "wasm32")))]
pub mod clap_host;
#[cfg(feature = "all_modules")]
pub mod comping;
pub mod cue_mix;
pub mod dj_fx;
#[cfg(feature = "all_modules")]
pub mod dj_mixer;
pub mod dmx_out;
#[cfg(feature = "all_modules")]
pub mod effects_processor;
#[cfg(feature = "all_modules")]
pub mod external_hardware_fx;
pub mod filter_selection;
pub mod fm;
#[cfg(feature = "all_modules")]
pub mod hardware_ping;
pub mod macro_node;
pub mod metronome;
#[cfg(feature = "all_modules")]
pub mod midi_utilities;
pub mod osc_out;
#[cfg(feature = "all_modules")]
pub mod sampling_recorder;
pub mod shm;
pub mod shm_sink;
pub mod spectral_demask;
pub mod synth;
#[cfg(feature = "all_modules")]
pub mod tuning_node;
pub mod video_out;
#[cfg(feature = "all_modules")]
pub mod voice_combiner;
#[cfg(feature = "all_modules")]
pub mod wfs;
