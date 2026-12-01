//! Zero-allocation Web Live Session Launcher, smooth `morph_to_section` transition DSP,
//! and independent multi-pad Master Punch-In FX bindings for [`crate::WasmAudioRuntime`] (`M39.7`).

use tonalang::runtime::live_control::{LaunchQuantization, PunchInFxKind};
use wasm_bindgen::prelude::*;

use crate::{
    WasmAudioRuntime, constants::DEFAULT_BEATS_PER_BAR, node_lookup::parse_punch_in_fx_slug,
};

const MIN_MORPH_BARS: f64 = 0.25;
const MAX_MORPH_BARS: f64 = 32.0;
const DEFAULT_MORPH_BARS: f64 = 4.0;
const MIN_MORPH_BPM: f64 = 20.0;
const MORPH_SVF_MIN_HZ: f32 = 950.0;
const MORPH_SVF_MAX_HZ: f32 = 16_000.0;
const MORPH_DECLICK_FRAMES: usize = 64;

/// Zero-allocation smooth Web section morph controller (`M39.7`).
///
/// Instead of snapping the playhead directly to a target beat like a plain seek, progressively
/// hands off tracks into the target section via [`tonalang::runtime::live_control::LiveSessionLauncher`]
/// across `duration_beats`, applying a continuous equal-power transition contour and resonant SVF sweep
/// with zero heap allocations on the audio thread.
#[derive(Debug, Clone)]
pub struct WebSectionMorphState {
    sample_rate: f32,
    active: bool,
    target_section_idx: usize,
    elapsed_beats: f64,
    duration_beats: f64,
    handed_off_mask: u64,
    svf_ic1_l: f32,
    svf_ic2_l: f32,
    svf_ic1_r: f32,
    svf_ic2_r: f32,
    last_out_l: f32,
    last_out_r: f32,
    declick_pos: usize,
    declick_start_l: f32,
    declick_start_r: f32,
}

impl WebSectionMorphState {
    #[must_use]
    pub(crate) const fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate,
            active: false,
            target_section_idx: 0,
            elapsed_beats: 0.0,
            duration_beats: 16.0,
            handed_off_mask: 0,
            svf_ic1_l: 0.0,
            svf_ic2_l: 0.0,
            svf_ic1_r: 0.0,
            svf_ic2_r: 0.0,
            last_out_l: 0.0,
            last_out_r: 0.0,
            declick_pos: MORPH_DECLICK_FRAMES,
            declick_start_l: 0.0,
            declick_start_r: 0.0,
        }
    }

    pub(crate) const fn reset(&mut self) {
        self.active = false;
        self.elapsed_beats = 0.0;
        self.handed_off_mask = 0;
        self.svf_ic1_l = 0.0;
        self.svf_ic2_l = 0.0;
        self.svf_ic1_r = 0.0;
        self.svf_ic2_r = 0.0;
        self.declick_pos = MORPH_DECLICK_FRAMES;
    }

    pub(crate) const fn start(&mut self, target_section_idx: usize, duration_beats: f64) {
        self.active = true;
        self.target_section_idx = target_section_idx;
        self.elapsed_beats = 0.0;
        self.duration_beats = if duration_beats > 1.0 {
            duration_beats
        } else {
            1.0
        };
        self.handed_off_mask = 0;
        self.svf_ic1_l = 0.0;
        self.svf_ic2_l = 0.0;
        self.svf_ic1_r = 0.0;
        self.svf_ic2_r = 0.0;
        self.declick_pos = MORPH_DECLICK_FRAMES;
    }

    #[must_use]
    pub(crate) const fn is_active(&self) -> bool {
        self.active
    }

    #[must_use]
    pub(crate) fn progress(&self) -> f32 {
        if !self.active {
            return 1.0;
        }
        (self.elapsed_beats / self.duration_beats.max(1.0)).clamp(0.0, 1.0) as f32
    }

    /// Triggers staggered per-track handoffs into `target_section_idx` as the morph advances.
    pub(crate) fn advance_track_handoffs(
        &mut self,
        launcher: &mut tonalang::runtime::live_control::LiveSessionLauncher,
        runtime: &mut tonalang::runtime::AudioRuntime,
        frames: usize,
    ) {
        if !self.active {
            return;
        }
        let bpm = runtime.bpm.max(MIN_MORPH_BPM);
        let delta_beats = (frames as f64 / f64::from(self.sample_rate.max(1.0))) * (bpm / 60.0);
        self.elapsed_beats = (self.elapsed_beats + delta_beats).min(self.duration_beats);
        let progress = (self.elapsed_beats / self.duration_beats.max(1.0)).clamp(0.0, 1.0);

        let track_count = launcher.tracks.len().min(64);
        let mut any_handed_off = false;
        for track_idx in 0..track_count {
            let bit = 1_u64 << track_idx;
            if (self.handed_off_mask & bit) != 0 {
                continue;
            }
            // Stagger track handoffs across progress 0.25..0.75 (or midpoint 0.5 for single track).
            let threshold = if track_count <= 1 {
                0.5
            } else {
                0.25 + 0.50 * ((track_idx as f64) / ((track_count - 1) as f64))
            };
            if progress >= threshold || progress >= 0.999 {
                let _ok = launcher.launch_clip_slot_idx(
                    runtime,
                    track_idx,
                    self.target_section_idx,
                    true,
                );
                self.handed_off_mask |= bit;
                any_handed_off = true;
            }
        }
        if any_handed_off {
            self.declick_start_l = self.last_out_l;
            self.declick_start_r = self.last_out_r;
            self.declick_pos = 0;
        }
        if self.elapsed_beats >= self.duration_beats - 1.0e-6 {
            self.active = false;
        }
    }

    /// Applies the continuous equal-power transition contour, resonant morph filter sweep, and
    /// 64-sample de-click handoff smoothing in-place with zero heap allocations.
    pub(crate) fn apply_transition_dsp(&mut self, left: &mut [f32], right: &mut [f32]) {
        let frames = left.len().min(right.len());
        if frames == 0 {
            return;
        }
        if !self.active && self.declick_pos >= MORPH_DECLICK_FRAMES {
            self.last_out_l = left[frames - 1];
            self.last_out_r = right[frames - 1];
            return;
        }

        let p = self.progress();
        let arch = audio_engine::fast_math::fast_sin(core::f32::consts::PI * p);
        let arch_sq = arch * arch;
        // Equal-power dip contour (never drops below 0.82 so transition stays continuous & musical)
        let contour_gain = 1.0 - 0.18 * arch_sq;
        let wet_filter = (0.65 * arch_sq).clamp(0.0, 0.70);
        let sr = self.sample_rate.max(8_000.0);
        let cutoff_hz = (MORPH_SVF_MAX_HZ - (MORPH_SVF_MAX_HZ - MORPH_SVF_MIN_HZ) * arch_sq)
            .clamp(200.0, sr * 0.42);
        let g = (core::f32::consts::PI * cutoff_hz / sr).tan();
        let k = 1.0 / (0.707 + 0.9 * arch_sq);
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;

        for i in 0..frames {
            let mut l = left[i];
            let mut r = right[i];

            if self.declick_pos < MORPH_DECLICK_FRAMES {
                let angle = ((self.declick_pos as f32) / (MORPH_DECLICK_FRAMES as f32))
                    * core::f32::consts::FRAC_PI_2;
                let w_old = audio_engine::fast_math::fast_cos(angle);
                let w_new = audio_engine::fast_math::fast_sin(angle);
                l = w_old * self.declick_start_l + w_new * l;
                r = w_old * self.declick_start_r + w_new * r;
                self.declick_pos += 1;
            }

            if self.active && wet_filter > 1.0e-4 {
                let v3_l = l - self.svf_ic2_l;
                let v1_l = a1 * self.svf_ic1_l + a2 * v3_l;
                let v2_l = self.svf_ic2_l + a2 * self.svf_ic1_l + a3 * v3_l;
                self.svf_ic1_l = 2.0 * v1_l - self.svf_ic1_l;
                self.svf_ic2_l = 2.0 * v2_l - self.svf_ic2_l;

                let v3_r = r - self.svf_ic2_r;
                let v1_r = a1 * self.svf_ic1_r + a2 * v3_r;
                let v2_r = self.svf_ic2_r + a2 * self.svf_ic1_r + a3 * v3_r;
                self.svf_ic1_r = 2.0 * v1_r - self.svf_ic1_r;
                self.svf_ic2_r = 2.0 * v2_r - self.svf_ic2_r;

                l = (l * (1.0 - wet_filter) + v2_l * wet_filter) * contour_gain;
                r = (r * (1.0 - wet_filter) + v2_r * wet_filter) * contour_gain;
            }

            left[i] = l;
            right[i] = r;
        }
        self.last_out_l = left[frames - 1];
        self.last_out_r = right[frames - 1];
    }
}

#[wasm_bindgen]
impl WasmAudioRuntime {
    /// Independently launches a single track's clip slot from `section_ref` (name or 0-based index)
    /// without jumping transport or affecting sibling tracks (`0` RT allocations).
    pub fn launch_clip_slot(&mut self, track_id: &str, section_ref: &str, now: bool) -> bool {
        self.section_morph.reset();
        self.session_launcher
            .launch_clip_slot(&mut self.runtime, track_id, section_ref, now)
    }

    /// Launches an entire scene (`section_ref`: name or 0-based index) coherently across all tracks
    /// at the active launch quantization boundary (or immediately when `now == true`).
    pub fn launch_scene(&mut self, section_ref: &str, now: bool) -> bool {
        self.section_morph.reset();
        self.session_launcher
            .launch_scene(&mut self.runtime, section_ref, now)
    }

    /// Stops ONLY `track_id` cleanly (audibly silencing its voices while sibling tracks continue
    /// uninterrupted) with zero RT allocations.
    pub fn stop_clip_track(&mut self, track_id: &str, now: bool) -> bool {
        self.session_launcher
            .stop_clip_track(&mut self.runtime, track_id, now)
    }

    /// Sets the Live Session launch quantization interval in beats (`0.0`, `0.25`, `1.0`, `4.0`, `8.0`, `16.0`).
    /// Non-finite values sanitize to `0.0` (immediate launch).
    pub fn set_launch_quantize(&mut self, quantize_beats: f64) {
        let safe_beats = if quantize_beats.is_finite() {
            quantize_beats.max(0.0)
        } else {
            0.0
        };
        self.session_launcher.set_quantize_beats(safe_beats);
    }

    /// Sets the Live Session launch quantization from a string token (`"1/4"`, `"1bar"`, `"2bars"`, `"none"`).
    pub fn set_launch_quantize_token(&mut self, token: &str) {
        self.session_launcher
            .set_launch_quantization(LaunchQuantization::parse(token));
    }

    /// Configures a distinct follow action (`"next"`, `"repeat"`, `"random"`, `"first"`, `"stop"`,
    /// `"back"`, or `"#section"`) for `section_ref` with `repeats` cycles.
    pub fn set_follow_action(&mut self, section_ref: &str, action: &str, repeats: u32) -> bool {
        self.session_launcher.set_follow_action_by_name(
            section_ref,
            action,
            (repeats > 0).then_some(repeats),
        )
    }

    /// Configures a per-cell `(section_ref, track_id)` follow action independently of sibling
    /// tracks in the same scene (`0` RT allocations, `M40.5`).
    pub fn set_cell_follow_action(
        &mut self,
        section_ref: &str,
        track_id: &str,
        action: &str,
        repeats: u32,
    ) -> bool {
        self.session_launcher.set_cell_follow_action_by_name(
            section_ref,
            track_id,
            action,
            (repeats > 0).then_some(repeats),
        )
    }

    /// Smoothly morphs playback into `section_name` (with or without leading `#`) over `morph_bars`
    /// bars (`0.25..=32.0`) using staggered per-track handoffs, a resonant filter contour, and
    /// click-free equal-power crossfading. Returns the resolved transition duration in beats.
    ///
    /// # Errors
    ///
    /// Returns an error string if no graph is loaded or `section_name` does not match any section.
    pub fn morph_to_section(&mut self, section_name: &str, morph_bars: f64) -> Result<f64, String> {
        if self.runtime.current_graph.is_none() {
            return Err(String::from("No compiled graph loaded in WasmAudioRuntime"));
        }
        let Some(target_idx) = self.session_launcher.resolve_section_index(section_name) else {
            return Err(format!(
                "Section '{section_name}' not found in WasmAudioRuntime"
            ));
        };
        let clamped_bars = if morph_bars.is_finite() {
            morph_bars.clamp(MIN_MORPH_BARS, MAX_MORPH_BARS)
        } else {
            DEFAULT_MORPH_BARS
        };
        let bpb = if self.runtime.beats_per_bar.is_finite() && self.runtime.beats_per_bar > 0.0 {
            self.runtime.beats_per_bar
        } else {
            DEFAULT_BEATS_PER_BAR
        };
        let duration_beats = clamped_bars * bpb;
        self.section_morph.start(target_idx, duration_beats);
        Ok(duration_beats)
    }

    /// Returns `true` while a smooth Web `morph_to_section` transition is in progress.
    #[must_use]
    pub fn is_morphing(&self) -> bool {
        self.section_morph.is_active() && self.section_morph.progress() < 1.0
    }

    /// Returns normalized morph progress in `[0.0, 1.0]` (`1.0` when idle).
    #[must_use]
    pub fn morph_progress(&self) -> f32 {
        self.section_morph.progress()
    }

    /// Returns all session-overridden tracks cleanly back to the `song { }` arrangement timeline.
    pub fn back_to_arrangement(&mut self, now: bool) {
        self.section_morph.reset();
        self.session_launcher
            .back_to_arrangement(&mut self.runtime, now);
    }

    /// Returns `true` when any track is overridden by Session View (playing clip, queued, or stopped).
    #[must_use]
    pub fn has_session_overrides(&self) -> bool {
        self.session_launcher.has_any_override()
    }

    /// Engages (`active = true`) or releases (`active = false`) a single Master Punch-In FX pad
    /// (`"stutter16"`, `"stutter32"`, `"tape_stop"`, `"spin_up"`, `"dj_filter_lp"`, `"dj_filter_hp"`,
    /// `"space_wash"`, `"freeze"`, `"bit_crush"`, `"rhythmic_gate"`, `"sub_drop"`) at `intensity`
    /// (`0.0..=1.0`) without affecting other held pads (`0` RT allocations), returning the active pad bitmask.
    ///
    /// # Errors
    ///
    /// Returns an error string if `fx_slug` is not a recognized punch-in effect identifier.
    pub fn set_punch_in_pad(
        &mut self,
        fx_slug: &str,
        active: bool,
        intensity: f32,
    ) -> Result<u16, String> {
        let fx = parse_punch_in_fx_slug(fx_slug)?;
        self.set_punch_in_pad_in_place(fx, active, intensity);
        Ok(self.master_punch_in_fx.active_mask())
    }

    /// Arms or disarms Live Session-to-Arrangement recording (`0` RT allocations).
    pub fn set_session_recording_armed(&mut self, armed: bool) {
        if armed {
            self.session_spans_drained = false;
        }
        self.session_launcher
            .set_recording_armed(armed, self.runtime.current_beat);
    }

    /// Disarms (if still armed) and drains all captured Live Session-to-Arrangement spans
    /// (including autonomous follow-action transitions) as strongly-typed JSON (`M40.5`).
    ///
    /// # Errors
    ///
    /// Returns an error string if JSON serialization fails.
    pub fn drain_session_recorded_spans_json(&mut self) -> Result<String, String> {
        if self.is_session_recording_armed() {
            self.session_launcher
                .set_recording_armed(false, self.runtime.current_beat);
        }
        if self.session_spans_drained {
            let empty: [tonalang::runtime::live_control::SessionRecordingSpan; 0] = [];
            return serde_json::to_string(&empty)
                .map_err(|err| format!("Failed to serialize recorded session spans: {err}"));
        }
        self.session_spans_drained = true;
        let spans = self.session_launcher.recorded_spans();
        serde_json::to_string(&spans)
            .map_err(|err| format!("Failed to serialize recorded session spans: {err}"))
    }

    /// Returns `true` when Live Session-to-Arrangement recording is currently armed.
    #[must_use]
    pub fn is_session_recording_armed(&self) -> bool {
        self.session_launcher.quantize_beats() >= 0.0 && self.session_launcher.is_recording_armed()
    }

    /// Returns the bitmask of currently held Master Punch-In FX pads (`1 << fx.index()`).
    #[must_use]
    pub fn active_punch_in_mask(&self) -> u16 {
        let mask = self.master_punch_in_fx.active_mask();
        if self.master_punch_in_fx.is_engaged_or_releasing() || mask != 0 {
            mask
        } else {
            0
        }
    }

    /// Releases all active Master Punch-In FX pads cleanly (`0` RT allocations).
    pub fn clear_all_punch_in_pads(&mut self) {
        self.master_punch_in_fx.clear_all_pads();
        self.punch_in_active = false;
    }

    /// Returns a JSON snapshot of the Live Session launcher state for UI synchronization (off-RT).
    ///
    /// # Errors
    ///
    /// Returns an error string if JSON serialization fails.
    pub fn session_state_json(&self) -> Result<String, String> {
        let snapshot = self.session_launcher.status_snapshot();
        serde_json::to_string(&snapshot)
            .map_err(|err| format!("Failed to serialize SessionLauncherStatusDto: {err}"))
    }
}

impl WasmAudioRuntime {
    /// Zero-allocation internal helper driving the real post-mix `MasterPunchInFxProcessor`.
    pub(crate) fn set_punch_in_pad_in_place(
        &mut self,
        fx: PunchInFxKind,
        active: bool,
        intensity: f32,
    ) {
        let safe_intensity = if intensity.is_finite() {
            intensity.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.master_punch_in_fx.set_pad(fx, active, safe_intensity);
        if fx == PunchInFxKind::SubDrop && !active {
            for slot in &self.lookup.nodes {
                self.runtime.context.state.inject_midi_event_in_place(
                    slot.node_id,
                    audio_engine::events::TimedMidiEvent {
                        timing: 0,
                        event: audio_engine::data_model::MidiEvent::NoteOff {
                            channel: 0,
                            note: crate::constants::PUNCH_SUB_DROP_MIDI_NOTE,
                            velocity: 0.0,
                        },
                    },
                );
            }
        }
        self.punch_in_active = self.master_punch_in_fx.active_mask() != 0;
    }
}
