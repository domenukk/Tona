//! MIDI and MPE event dispatch, voice allocation, and chord stereo scatter helpers for [`PolySynthNode`].

use super::{
    node::{MAX_PENDING_MIDI, MONO_NOTE_STACK_CAP, MonoHeldNote, PolySynthNode},
    patch::PolySynthPatch,
    state::PolySynthState,
    voice::{PolyVoice, Voice},
    voices::OscillatorVoice,
};
use crate::{
    events::{MidiEvent, TimedMidiEvent},
    fast_math::FastMathExt,
};

/// Pitch at the centre of the keyboard stereo image (E4).
pub(super) const KEYBOARD_PAN_CENTER_MIDI: f32 = 64.0;
/// Semitones from the centre at which a voice reaches [`MAX_KEYBOARD_PAN`].
pub(super) const KEYBOARD_PAN_SPAN_SEMITONES: f32 = 24.0;
/// Widest keyboard pan position (a player's-perspective piano image, not hard-panned voices).
pub(super) const MAX_KEYBOARD_PAN: f32 = 0.36;
/// Notes at or below this pitch (A2, 110 Hz) stay centred so the low end remains mono.
pub(super) const KEYBOARD_PAN_BASS_MIDI: f32 = 45.0;
/// Semitones above [`KEYBOARD_PAN_BASS_MIDI`] over which panning fades in.
pub(super) const KEYBOARD_PAN_BASS_FADE_SEMITONES: f32 = 12.0;
/// Reference tuning for converting voice frequency to MIDI pitch.
pub(super) const A4_HZ: f32 = 440.0;
pub(super) const A4_MIDI: f32 = 69.0;
pub(super) const SEMITONES_PER_OCTAVE: f32 = 12.0;
/// Reciprocal of [`SEMITONES_PER_OCTAVE`] for pure `f32` equal-temperament conversion.
const INV_SEMITONES_PER_OCTAVE: f32 = 1.0 / SEMITONES_PER_OCTAVE;
/// Highest standard MIDI note index stored in [`crate::fast_math::midi_note_to_freq`].
const MAX_TABLE_MIDI_NOTE: f32 = 127.0;
/// Golden-ratio conjugate (`(3 - sqrt(5)) / 2 * 2^64`) for pure-integer voice start-phase seeding.
const GOLDEN_PHASE_STEP_U64: u64 = 0x61C8_8646_80B5_83EB;
/// Widest stereo offset a chord tone receives from its pitch rank within the held chord.
pub(super) const MAX_CHORD_SCATTER_PAN: f32 = 0.60;

/// Stereo slot in `[-1, 1]` of the chord tone at `rank` (0 = lowest) among `held_count` held
/// keys; a single held note stays centred. Two tones split left and right. Three or more follow
/// `-cos(2π (rank + ½) / held_count)`: the slots sum to zero, so every chord is balanced whatever
/// its pitches, and they mirror around the middle rank (outer tones on one side, inner tones on
/// the other), so a pitch tilt such as a high-pass thinning the lowest tone cannot pull the
/// chord towards one side.
pub(super) fn chord_rank_scatter(rank: usize, held_count: usize) -> f32 {
    match held_count {
        0 | 1 => 0.0,
        2 => {
            if rank == 0 {
                -1.0
            } else {
                1.0
            }
        }
        _ => {
            let phase = core::f32::consts::TAU * (rank as f32 + 0.5) / held_count as f32;
            -crate::fast_math::fast_cos(phase)
        }
    }
}

/// Stereo position of a voice from its pitch: low notes left, high notes right (scaled by
/// `keyboard_depth`, 0 = centred solo voice, 1 = full piano image), plus its smoothed chord slot
/// `chord_scatter` (see [`chord_rank_scatter`]), bass centred.
///
/// The position depends only on the note and its rank in the held chord, never on voice slots
/// or MPE channel order, so strummed chords stay balanced and voices glide instead of jumping.
pub(super) fn voice_pan(freq_hz: f32, chord_scatter: f32, keyboard_depth: f32) -> f32 {
    if freq_hz <= 0.0 || !freq_hz.is_finite() {
        return 0.0;
    }
    let midi = A4_MIDI + SEMITONES_PER_OCTAVE * (freq_hz / A4_HZ).fast_log2();
    let bass_weight =
        ((midi - KEYBOARD_PAN_BASS_MIDI) / KEYBOARD_PAN_BASS_FADE_SEMITONES).clamp(0.0, 1.0);
    let keyboard_position =
        ((midi - KEYBOARD_PAN_CENTER_MIDI) / KEYBOARD_PAN_SPAN_SEMITONES).clamp(-1.0, 1.0);
    let position = keyboard_position * MAX_KEYBOARD_PAN * keyboard_depth.clamp(0.0, 1.0)
        + chord_scatter.clamp(-1.0, 1.0) * MAX_CHORD_SCATTER_PAN;
    (position * bass_weight).clamp(-1.0, 1.0)
}

impl PolySynthNode {
    pub fn handle_midi_event_impl(&mut self, event: TimedMidiEvent) {
        self.woke_by_message = true;
        if self.pending_midi_len < MAX_PENDING_MIDI {
            self.pending_midi[self.pending_midi_len] = event;
            self.pending_midi_len += 1;
        }
    }

    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        use crate::buffer_pool::Poolable;
        self.woke_by_message = true;
        match message {
            crate::graph::GraphMessage::HardStop => {
                self.reset_impl();
            }
            crate::graph::GraphMessage::LoadScl { data } => {
                crate::modules::tuning_helpers::apply_load_scl(&mut self.state.tuning_table, &data);
            }
            crate::graph::GraphMessage::LoadKbm { data } => {
                crate::modules::tuning_helpers::apply_load_kbm(&mut self.state.tuning_table, &data);
            }
            crate::graph::GraphMessage::TriggerNote { note, velocity } => {
                let event = MidiEvent::NoteOn {
                    channel: 0,
                    note,
                    velocity,
                };
                self.handle_midi_event_impl(TimedMidiEvent { timing: 0, event });
            }
            crate::graph::GraphMessage::ReleaseNote { note } => {
                let event = MidiEvent::NoteOff {
                    channel: 0,
                    note,
                    velocity: 0.0,
                };
                self.handle_midi_event_impl(TimedMidiEvent { timing: 0, event });
            }
            crate::graph::GraphMessage::MidiEvent(events) => {
                for &ev in &events {
                    self.handle_midi_event_impl(ev);
                }
                TimedMidiEvent::return_to_global(events);
            }
            crate::graph::GraphMessage::KillLowestPriorityVoice => {
                let mut lowest_priority = f32::MAX;
                let mut best_idx = None;
                for (i, slot) in self.voices.iter().enumerate() {
                    if let Some(voice) = slot
                        && !voice.is_finished()
                        && !voice.is_fast_releasing()
                    {
                        let p = voice.get_priority();
                        if p < lowest_priority {
                            lowest_priority = p;
                            best_idx = Some(i);
                        }
                    }
                }
                if let Some(idx) = best_idx
                    && let Some(voice) = &mut self.voices[idx]
                {
                    voice.trigger_release_fast();
                    self.voice_to_note[idx] = None;
                }
            }
            crate::graph::GraphMessage::Custom(state_any) => {
                if let Some(state) = state_any.as_any().downcast_ref::<PolySynthState>() {
                    self.state.clone_from(state);
                    self.sync_fields_from_state();
                }
            }
            _ => {}
        }
    }

    fn push_mono_note(&mut self, channel: u8, note: u8, velocity: f32) {
        self.remove_mono_note(channel, note);
        if self.mono_note_stack_len >= MONO_NOTE_STACK_CAP {
            self.mono_note_stack.copy_within(1..MONO_NOTE_STACK_CAP, 0);
            self.mono_note_stack_len = MONO_NOTE_STACK_CAP - 1;
        }
        self.mono_note_stack[self.mono_note_stack_len] = MonoHeldNote {
            channel,
            note,
            velocity,
        };
        self.mono_note_stack_len += 1;
    }

    fn remove_mono_note(&mut self, channel: u8, note: u8) {
        let mut write = 0usize;
        for read in 0..self.mono_note_stack_len {
            let entry = self.mono_note_stack[read];
            if !(entry.channel == channel && entry.note == note) {
                self.mono_note_stack[write] = entry;
                write += 1;
            }
        }
        self.mono_note_stack_len = write;
    }

    fn retarget_mono_voice(
        &mut self,
        (channel, note, velocity): (u8, u8, f32),
        patch: PolySynthPatch,
        timing: u32,
        from_release_return: bool,
    ) {
        let idx = 0;
        let freq = Self::frequency_from_note(
            f32::from(note),
            self.state
                .tuning_table
                .as_ref()
                .map(|t| t.as_ref().as_ref()),
        );
        let target_phase_inc = freq * self.sample_rate.recip();
        let is_legato_mode = self.state.legato || self.state.voice_mode >= 1.5;

        let needs_allocation = if let Some(poly_voice) = &mut self.voices[idx] {
            let was_active = !poly_voice.is_finished();
            let prev_inc = match poly_voice {
                PolyVoice::Oscillator(osc) if was_active => Some(osc.phase_inc),
                _ => None,
            };
            if let PolyVoice::Oscillator(osc) = poly_voice {
                osc.sample_rate_inv = self.sample_rate.recip();
                osc.base_phase_inc = target_phase_inc;
                if !from_release_return || self.voice_to_channel[idx] != channel {
                    osc.pitch_bend_ratio = 1.0;
                }
                osc.target_phase_inc = target_phase_inc;
                osc.velocity = velocity;
                osc.waveform = patch;
                osc.waveform_secondary = self.state.waveform_secondary;
                osc.is_fast_release = false;
            }
            if was_active {
                poly_voice.update_params(&self.state);
            } else {
                poly_voice.init_from_state(&self.state, prev_inc);
            }
            if let PolyVoice::Oscillator(osc) = poly_voice {
                if is_legato_mode && (was_active || from_release_return) {
                    osc.setup_envelopes(self.sample_rate);
                    osc.envelope.trigger_legato();
                    osc.amp_curve_envelope.trigger_legato();
                    osc.filter_envelope.trigger_legato();
                } else {
                    self.note_trigger_counter = self.note_trigger_counter.wrapping_add(1);
                    osc.apply_slop_seed(idx as u32, self.note_trigger_counter as u32);
                    osc.trigger_abs_sample = self.abs_sample_counter + i64::from(timing);
                    osc.setup_envelopes(self.sample_rate);
                    if was_active {
                        osc.envelope.state = crate::dsp::envelope::EnvelopeState::Attack;
                        osc.amp_curve_envelope
                            .retrigger_from_level(osc.envelope.current_level);
                        osc.filter_envelope
                            .retrigger_from_level(osc.filter_envelope.current_level);
                        osc.pitch_envelope.state = crate::dsp::envelope::EnvelopeState::Attack;
                    } else {
                        osc.envelope.trigger();
                        osc.amp_curve_envelope.trigger();
                        osc.filter_envelope.trigger();
                        osc.pitch_envelope.trigger();
                    }
                }
                // Snap pitch immediately only from idle; active voice retargeting slews smoothly
                // via `apply_glide` (portamento when `glide > 0.001`, or 0.8 ms de-click slew when
                // `glide <= 0.001`) so keytracked filter cutoff never jumps discontinuously.
                if !was_active {
                    osc.phase_inc = osc.target_phase_inc;
                }
            }
            false
        } else {
            true
        };

        if needs_allocation {
            self.note_trigger_counter = self.note_trigger_counter.wrapping_add(1);
            let mut voice = OscillatorVoice::new(patch, freq, velocity, self.sample_rate);
            voice.apply_slop_seed(idx as u32, self.note_trigger_counter as u32);
            voice.trigger_abs_sample = self.abs_sample_counter + i64::from(timing);
            voice.target_phase_inc = target_phase_inc;
            if self.state.unison > 0.0 || matches!(patch, PolySynthPatch::Supersaw) {
                voice.set_start_phase_with_trigger_u64(0, self.note_trigger_counter);
            }
            self.install_oscillator_voice(idx, voice);
            if let Some(poly_voice) = &mut self.voices[idx] {
                poly_voice.init_from_state(&self.state, None);
            }
        }

        self.voice_to_note[idx] = Some((channel, note));
        self.voice_to_channel[idx] = channel;
        self.voice_to_timing[idx] = timing;
        if !from_release_return {
            self.voice_scatter_snap[idx] = true;
        }
    }

    #[inline]
    #[must_use]
    const fn is_mono_mode(&self) -> bool {
        self.max_voices == 1 || self.state.voice_mode >= 1.0 || self.state.legato
    }

    fn handle_note_off_event(&mut self, channel: u8, note: u8, timing: u32, waveform_base: f32) {
        if self.is_mono_mode() {
            self.remove_mono_note(channel, note);
            if self.voice_to_note[0] == Some((channel, note)) {
                if self.mono_note_stack_len > 0 {
                    let prev = self.mono_note_stack[self.mono_note_stack_len - 1];
                    let patch = self
                        .state
                        .channel_map
                        .get(prev.channel as usize)
                        .copied()
                        .flatten()
                        .or_else(|| PolySynthPatch::from_f32(waveform_base))
                        .unwrap_or(PolySynthPatch::Saw);
                    self.retarget_mono_voice(
                        (prev.channel, prev.note, prev.velocity),
                        patch,
                        timing,
                        true,
                    );
                } else {
                    if let Some(voice) = &mut self.voices[0] {
                        voice.trigger_release();
                    }
                    self.voice_to_note[0] = None;
                }
            }
            for idx in 1..self.voices.len().min(self.voice_to_note.len()) {
                if self.voice_to_note[idx] == Some((channel, note)) {
                    if let Some(voice) = &mut self.voices[idx] {
                        voice.trigger_release();
                    }
                    self.voice_to_note[idx] = None;
                }
            }
            return;
        }
        if let Some(idx) = self.find_voice_for_note(channel, note) {
            if let Some(voice) = &mut self.voices[idx] {
                voice.trigger_release();
            }
            self.voice_to_note[idx] = None;
        }
    }

    fn dispatch_poly_note_on(
        &mut self,
        (channel, note, velocity): (u8, u8, f32),
        timing: u32,
        patch: PolySynthPatch,
    ) {
        let mut retriggered_voice_state = None;
        if let Some(j) = self.find_voice_for_note(channel, note) {
            let limit = self.max_voices.max(1);
            if let Some(h_idx) = self.find_headroom_slot(limit) {
                self.evict_voice_to_headroom(j, h_idx);
            } else if let Some(voice) = &mut self.voices[j] {
                if let PolyVoice::Oscillator(osc) = voice
                    && !osc.is_finished()
                    && osc.envelope.current_level > 1e-5
                {
                    retriggered_voice_state =
                        Some((osc.filter_envelope.current_level, osc.phase_inc));
                }
                voice.trigger_release_fast();
                self.voice_to_note[j] = None;
            }
        }
        let (idx, stolen_voice_state) =
            self.allocate_voice_preserving_filter_env(patch, note, velocity);
        let inherited_state = stolen_voice_state.or(retriggered_voice_state);
        let freq = Self::frequency_from_note(
            f32::from(note),
            self.state
                .tuning_table
                .as_ref()
                .map(|t| t.as_ref().as_ref()),
        );
        self.note_trigger_counter = self.note_trigger_counter.wrapping_add(1);
        let mut voice = OscillatorVoice::new(patch, freq, velocity, self.sample_rate);
        voice.apply_slop_seed(idx as u32, self.note_trigger_counter as u32);
        let trig_abs = self.abs_sample_counter + i64::from(timing);
        voice.trigger_abs_sample = trig_abs;
        let active_other_voices = self
            .voices
            .iter()
            .enumerate()
            .filter(|&(slot_idx, slot)| {
                slot_idx != idx && slot.as_ref().is_some_and(|v| !v.is_finished())
            })
            .count();
        let phase_seed = if channel > 0 {
            (channel as usize) - 1
        } else if self.state.slop.abs() > 1.0e-6 {
            (self.note_trigger_counter as usize).wrapping_sub(1)
        } else {
            active_other_voices
        };
        let unison_active = self.state.unison > 0.0 || matches!(patch, PolySynthPatch::Supersaw);
        let trigger_seed = if unison_active {
            self.note_trigger_counter
        } else {
            0
        };
        if phase_seed > 0 || trigger_seed > 0 {
            voice.set_start_phase_with_trigger_u64(
                (phase_seed as u64).wrapping_mul(GOLDEN_PHASE_STEP_U64),
                trigger_seed,
            );
        }
        let prior_inc = PolyVoice::closest_prior_phase_inc(
            &self.voices[..self.max_voices.min(self.voices.len())],
            voice.base_phase_inc,
            trig_abs,
        );

        let mut stolen_prev_inc = inherited_state.map(|(_, inc)| inc);
        if let Some((prev_fenv, _)) = inherited_state {
            voice.filter_envelope.retrigger_from_level(prev_fenv);
        }

        if let Some(PolyVoice::Oscillator(existing)) = &mut self.voices[idx] {
            if !existing.is_finished() && existing.envelope.current_level > 1e-5 {
                stolen_prev_inc = Some(existing.phase_inc);
                voice.envelope.current_level = existing.envelope.current_level;
                voice
                    .amp_curve_envelope
                    .retrigger_from_level(existing.envelope.current_level);
                voice
                    .filter_envelope
                    .retrigger_from_level(existing.filter_envelope.current_level);
                voice.pitch_envelope.current_level = existing.pitch_envelope.current_level;
                voice.pitch_envelope.state = crate::dsp::envelope::EnvelopeState::Attack;
                voice.phase = existing.phase;
                voice.cont_phase = existing.cont_phase;
                voice.sub_phases = existing.sub_phases;
                voice.sync_state = existing.sync_state;
                voice.prev_filter_input = existing.prev_filter_input;
                voice.prev_filter_input_r = existing.prev_filter_input_r;
                voice.prev_filter_output = existing.prev_filter_output;
                voice.prev_filter_output_r = existing.prev_filter_output_r;
                voice.oversample_gate_state = existing.oversample_gate_state;
                voice.oversampler_l = existing.oversampler_l;
                voice.oversampler_r = existing.oversampler_r;
                voice.svf_state = core::mem::take(&mut existing.svf_state);
                voice.svf_state_r = core::mem::take(&mut existing.svf_state_r);
            }
            **existing = voice;
        } else {
            self.install_oscillator_voice(idx, voice);
        }
        if let Some(poly_voice) = &mut self.voices[idx] {
            poly_voice.init_from_state(&self.state, prior_inc);
            if let (Some(prev), PolyVoice::Oscillator(osc)) = (stolen_prev_inc, poly_voice) {
                osc.phase_inc = prev;
            }
        }
        self.voice_to_note[idx] = Some((channel, note));
        self.voice_to_channel[idx] = channel;
        self.voice_to_timing[idx] = timing;
        self.voice_scatter_snap[idx] = stolen_prev_inc.is_none();
    }

    fn dispatch_control_change(&mut self, channel: u8, controller: u8, value: f32) {
        match controller {
            74 => self.modulate_channel(channel, None, None, Some(value)),
            71 => {
                let res = value.clamp(0.0, 1.0);
                self.resonance = res;
                self.state.resonance = res;
                for j in 0..self.max_voices.min(self.voices.len()) {
                    if let Some((c, _)) = self.voice_to_note[j]
                        && (c == channel || channel == 0)
                        && let Some(v) = &mut self.voices[j]
                    {
                        v.update_params(&self.state);
                    }
                }
            }
            5 => {
                self.state.glide = value.clamp(0.0, 1.0);
                for v in self.voices.iter_mut().flatten() {
                    v.update_params(&self.state);
                }
            }
            65 => {
                self.state.legato = value >= 0.5;
            }
            crate::dsp::sub_block_slicer::MIDI_CC_ALL_SOUND_OFF => {
                self.all_sound_off(channel);
            }
            crate::dsp::sub_block_slicer::MIDI_CC_ALL_NOTES_OFF => {
                self.all_notes_off(channel);
            }
            _ => {}
        }
    }

    pub(super) fn dispatch_midi_event(&mut self, timed_event: TimedMidiEvent, waveform_base: f32) {
        match timed_event.event {
            MidiEvent::NoteOn {
                channel,
                note,
                velocity,
            } => {
                if velocity > 0.0 {
                    let patch = self
                        .state
                        .channel_map
                        .get(channel as usize)
                        .copied()
                        .flatten()
                        .or_else(|| PolySynthPatch::from_f32(waveform_base))
                        .unwrap_or(PolySynthPatch::Saw);

                    if self.is_mono_mode() {
                        self.push_mono_note(channel, note, velocity);
                        self.retarget_mono_voice(
                            (channel, note, velocity),
                            patch,
                            timed_event.timing,
                            false,
                        );
                    } else {
                        self.dispatch_poly_note_on(
                            (channel, note, velocity),
                            timed_event.timing,
                            patch,
                        );
                    }
                } else {
                    self.handle_note_off_event(channel, note, timed_event.timing, waveform_base);
                }
            }
            MidiEvent::NoteOff { channel, note, .. } => {
                self.handle_note_off_event(channel, note, timed_event.timing, waveform_base);
            }
            MidiEvent::PitchBend { channel, value } => {
                self.modulate_channel(channel, Some(value), None, None);
            }
            MidiEvent::ChannelPressure { channel, pressure } => {
                self.modulate_channel(channel, None, Some(pressure), None);
            }
            MidiEvent::PolyPressure {
                channel,
                note,
                pressure,
            } => {
                if let Some(j) = self.find_voice_for_note(channel, note)
                    && let Some(v) = &mut self.voices[j]
                {
                    v.set_modulation(None, Some(pressure), None);
                    v.update_params(&self.state);
                }
            }
            MidiEvent::ControlChange {
                channel,
                controller,
                value,
            } => {
                self.dispatch_control_change(channel, controller, value);
            }
            _ => {}
        }
    }

    /// Installs `voice` into `self.voices[idx]` without RT `Box::new` allocation or RT
    /// `Arc<Vec<f32>>` drop by recycling pre-boxed slots and deferring displaced sample voices.
    fn install_oscillator_voice(&mut self, idx: usize, voice: OscillatorVoice) {
        if let Some(PolyVoice::Oscillator(existing)) = &mut self.voices[idx] {
            **existing = voice;
            return;
        }
        if let Some(displaced) = self.voices[idx].take()
            && self.retired_voices.len() < self.retired_voices.capacity()
        {
            self.retired_voices.push(displaced);
        }
        if let Some(PolyVoice::Oscillator(mut boxed)) = self.spare_osc_pool.pop() {
            *boxed = voice;
            self.voices[idx] = Some(PolyVoice::Oscillator(boxed));
        } else {
            self.voices[idx] = Some(PolyVoice::from_oscillator(voice));
        }
    }

    fn clear_mono_stack_for_channel(&mut self, channel: u8) {
        if channel == 0 {
            self.mono_note_stack_len = 0;
            return;
        }
        let mut write = 0usize;
        for read in 0..self.mono_note_stack_len {
            let entry = self.mono_note_stack[read];
            if entry.channel != channel {
                self.mono_note_stack[write] = entry;
                write += 1;
            }
        }
        self.mono_note_stack_len = write;
    }

    /// Silences a single voice slot in place without dropping `Option<PolyVoice>` or any
    /// heap-owned `SampleVoice` `Arc<Vec<f32>>` on the real-time audio thread.
    pub(super) fn silence_voice_in_place(voice: &mut Option<PolyVoice>) {
        // Max `f32` element count permitted by Rust's `isize::MAX` byte allocation limit;
        // guarantees `pos + step >= data.len()` in one step without overflowing `pos + step`.
        const SAMPLE_VOICE_SILENCE_ADVANCE: usize =
            (isize::MAX as usize) / core::mem::size_of::<f32>();
        // Bounded step for `LoadingVoice` whose `frames_elapsed` uses unchecked addition on
        // repeated `CC 120` calls while still finishing any loaded `SampleVoice` immediately.
        #[cfg(target_pointer_width = "64")]
        const LOADING_VOICE_SILENCE_ADVANCE: usize = 1 << 30;
        #[cfg(not(target_pointer_width = "64"))]
        const LOADING_VOICE_SILENCE_ADVANCE: usize = 1 << 20;

        match voice {
            Some(PolyVoice::Oscillator(osc)) => {
                osc.envelope.state = crate::dsp::envelope::EnvelopeState::Idle;
                osc.envelope.current_level = 0.0;
                osc.amp_curve_envelope.stage = crate::dsp::envelope_dahdsr::DahdsrStage::Idle;
                osc.amp_curve_envelope.current_level = 0.0;
                osc.filter_envelope.stage = crate::dsp::envelope_dahdsr::DahdsrStage::Idle;
                osc.filter_envelope.current_level = 0.0;
                osc.pitch_envelope.state = crate::dsp::envelope::EnvelopeState::Idle;
                osc.pitch_envelope.current_level = 0.0;
                osc.is_fast_release = false;
                osc.prev_filter_input = 0.0;
                osc.prev_filter_input_r = 0.0;
                osc.prev_filter_output = 0.0;
                osc.prev_filter_output_r = 0.0;
                osc.oversample_gate_state =
                    super::voices::oscillator_voice::OversampleGateState::Uninitialized;
                osc.oversampler_l.reset();
                osc.oversampler_r.reset();
                osc.sync_state = super::voices::oscillator_voice::HardSyncState::default();
                osc.svf_state = super::voices::oscillator_voice::VoiceSvfState::default();
                osc.svf_state_r = super::voices::oscillator_voice::VoiceSvfState::default();
            }
            Some(PolyVoice::Sample(sample)) if !sample.is_finished() => {
                sample.advance_time(SAMPLE_VOICE_SILENCE_ADVANCE);
            }
            Some(PolyVoice::Loading(loading)) if !loading.is_finished() => {
                loading.advance_time(LOADING_VOICE_SILENCE_ADVANCE);
            }
            Some(PolyVoice::Sample(_) | PolyVoice::Loading(_)) | None => {}
        }
    }

    fn all_sound_off(&mut self, channel: u8) {
        self.clear_mono_stack_for_channel(channel);
        let all_channels = channel == 0;
        for j in 0..self.voices.len() {
            let matches_ch = all_channels
                || self.voice_to_channel[j] == channel
                || self.voice_to_note[j].is_some_and(|(c, _)| c == channel);
            if matches_ch {
                Self::silence_voice_in_place(&mut self.voices[j]);
                self.voice_to_note[j] = None;
                self.voice_to_channel[j] = 0;
                self.voice_to_timing[j] = 0;
                self.voice_scatter[j].reset(0.0);
                self.voice_scatter_snap[j] = false;
            }
        }
        if all_channels {
            self.dc_x = [0.0; 2];
            self.dc_y = [0.0; 2];
            self.lp_out = [[0.0; 2]; 2];
        }
    }

    fn all_notes_off(&mut self, channel: u8) {
        self.clear_mono_stack_for_channel(channel);
        let all_channels = channel == 0;
        for j in 0..self.voices.len() {
            if let Some((c, _)) = self.voice_to_note[j]
                && (all_channels || c == channel)
            {
                if let Some(voice) = &mut self.voices[j] {
                    voice.trigger_release();
                }
                self.voice_to_note[j] = None;
            }
        }
    }

    pub(super) fn modulate_channel(
        &mut self,
        channel: u8,
        bend: Option<f32>,
        press: Option<f32>,
        timbre: Option<f32>,
    ) {
        for j in 0..self.max_voices.min(self.voices.len()) {
            let voice_ch = self.voice_to_note[j].map_or(self.voice_to_channel[j], |(c, _)| c);
            if (channel == 0 || voice_ch == channel)
                && let Some(v) = &mut self.voices[j]
                && !v.is_finished()
            {
                v.set_modulation(bend, press, timbre);
                v.update_params(&self.state);
            }
        }
    }

    fn find_headroom_slot(&self, limit: usize) -> Option<usize> {
        if limit >= self.voices.len() {
            return None;
        }
        for (offset, slot) in self.voices[limit..].iter().enumerate() {
            if slot.as_ref().is_none_or(PolyVoice::is_finished) {
                return Some(limit + offset);
            }
        }
        let mut quietest_idx = limit;
        let mut quietest_lvl = f32::MAX;
        for (offset, slot) in self.voices[limit..].iter().enumerate() {
            let lvl = match slot {
                Some(PolyVoice::Oscillator(osc)) => osc.envelope.current_level,
                Some(_) | None => 0.0,
            };
            if lvl < quietest_lvl {
                quietest_lvl = lvl;
                quietest_idx = limit + offset;
            }
        }
        Some(quietest_idx)
    }

    fn evict_voice_to_headroom(&mut self, victim_idx: usize, headroom_idx: usize) {
        self.voices.swap(victim_idx, headroom_idx);
        self.voice_scatter.swap(victim_idx, headroom_idx);
        self.voice_to_note[victim_idx] = None;
        self.voice_to_note[headroom_idx] = None;
        if let Some(stolen) = &mut self.voices[headroom_idx]
            && !stolen.is_finished()
        {
            stolen.trigger_release_fast();
        }
    }

    #[cfg(test)]
    pub(super) fn allocate_voice(
        &mut self,
        patch: PolySynthPatch,
        note: u8,
        velocity: f32,
    ) -> usize {
        self.allocate_voice_preserving_filter_env(patch, note, velocity)
            .0
    }

    pub(super) fn allocate_voice_preserving_filter_env(
        &mut self,
        _patch: PolySynthPatch,
        _note: u8,
        _velocity: f32,
    ) -> (usize, Option<(f32, f32)>) {
        let limit = self.max_voices.max(1).min(self.voices.len());

        for (i, slot) in self.voices.iter().enumerate().take(limit) {
            if slot.as_ref().is_none_or(PolyVoice::is_finished) {
                return (i, None);
            }
        }
        let mut best_release_idx: Option<usize> = None;
        let mut best_release_level: f32 = f32::MAX;
        for (i, slot) in self.voices.iter().enumerate().take(limit) {
            if let Some(PolyVoice::Oscillator(osc)) = slot
                && osc.envelope.state == crate::dsp::envelope::EnvelopeState::Release
                && osc.envelope.current_level < best_release_level
            {
                best_release_level = osc.envelope.current_level;
                best_release_idx = Some(i);
            }
        }
        let best_steal_idx = if let Some(idx) = best_release_idx {
            idx
        } else {
            let mut steal_idx = 0;
            let mut quietest_level = f32::MAX;
            let mut oldest_time = i64::MAX;
            for (i, slot) in self.voices.iter().enumerate().take(limit) {
                if let Some(PolyVoice::Oscillator(osc)) = slot {
                    let level = osc.envelope.current_level;
                    let age = osc.trigger_abs_sample;
                    if level < quietest_level - 0.05
                        || (level < quietest_level + 0.05 && age < oldest_time)
                    {
                        quietest_level = level;
                        oldest_time = age;
                        steal_idx = i;
                    }
                }
            }
            self.voice_limit_toast_pending = true;
            steal_idx
        };

        if let Some(h_idx) = self.find_headroom_slot(limit) {
            self.evict_voice_to_headroom(best_steal_idx, h_idx);
        } else {
            self.voice_to_note[best_steal_idx] = None;
        }
        let stolen_voice_state = match &self.voices[best_steal_idx] {
            Some(PolyVoice::Oscillator(osc))
                if !osc.is_finished() && osc.envelope.current_level > 1e-5 =>
            {
                Some((osc.filter_envelope.current_level, osc.phase_inc))
            }
            _ => None,
        };
        (best_steal_idx, stolen_voice_state)
    }

    /// Points every held voice at its pitch-rank slot in the held chord. Released voices keep
    /// their slot so chord tails never collapse onto the centre, and voices that just started a
    /// note jump straight to their slot.
    pub(super) fn update_chord_scatter_targets(&mut self) {
        self.held_notes_scratch.clear();
        for (index, entry) in self.voice_to_note.iter().enumerate().take(self.max_voices) {
            if let Some((_, note)) = entry {
                self.held_notes_scratch.push((*note, index));
            }
        }
        self.held_notes_scratch.sort_unstable();
        let held_count = self.held_notes_scratch.len();
        for (rank, &(_, index)) in self.held_notes_scratch.iter().enumerate() {
            let slot = chord_rank_scatter(rank, held_count);
            let freq_hz = self.voices[index]
                .as_ref()
                .map_or(0.0, PolyVoice::fundamental_hz);
            let base_pan = voice_pan(freq_hz, slot, self.state.keyboard_pan);
            let target_pan = if self.state.unison > 0.0 {
                base_pan * self.state.stereo_spread.clamp(0.0, 1.0)
            } else {
                base_pan
            };
            if core::mem::take(&mut self.voice_scatter_snap[index]) {
                self.voice_scatter[index].reset(target_pan);
            } else {
                self.voice_scatter[index].set_target(target_pan);
            }
        }
    }

    pub(super) fn find_voice_for_note(&self, channel: u8, note: u8) -> Option<usize> {
        for (idx, entry) in self.voice_to_note.iter().enumerate() {
            if let Some((c, n)) = entry
                && *c == channel
                && *n == note
            {
                return Some(idx);
            }
        }
        None
    }

    pub(super) fn frequency_from_note(note: f32, tuning: Option<&[f32]>) -> f32 {
        if let Some(tuning) = tuning {
            let idx = note.fast_round() as usize;
            if idx < tuning.len() {
                return tuning[idx];
            }
        }
        if (0.0..=MAX_TABLE_MIDI_NOTE).contains(&note) && note == f32::from(note as u8) {
            return crate::fast_math::midi_note_to_freq(note as u8);
        }
        A4_HZ * crate::fast_math::exp2_exact_f32((note - A4_MIDI) * INV_SEMITONES_PER_OCTAVE)
    }
}

#[cfg(test)]
mod tests {
    use alloc::{vec, vec::Vec};

    use super::*;

    #[test]
    fn test_frequency_from_note_matches_f64_reference_across_midi_range() {
        for note in 0_u8..=127 {
            let got = PolySynthNode::frequency_from_note(f32::from(note), None);
            let expected = crate::theory::midi_to_freq(f64::from(note)) as f32;
            assert!(
                (got - expected).abs() < 1.0e-4,
                "MIDI {note}: got {got}, expected {expected}"
            );
        }
        let fractional = PolySynthNode::frequency_from_note(69.5, None);
        let expected_frac = crate::theory::midi_to_freq(69.5) as f32;
        assert!(
            (fractional - expected_frac).abs() < 1.0e-3,
            "MIDI 69.5: got {fractional}, expected {expected_frac}"
        );
    }

    #[test]
    fn test_golden_ratio_u64_start_phase_matches_f64_seed() {
        for seed in 1_usize..=64 {
            let mut voice_u64 = OscillatorVoice::new(PolySynthPatch::Saw, 440.0, 0.8, 48_000.0);
            let mut voice_f64 = OscillatorVoice::new(PolySynthPatch::Saw, 440.0, 0.8, 48_000.0);
            voice_u64.set_start_phase_u64((seed as u64).wrapping_mul(GOLDEN_PHASE_STEP_U64));
            let phase_offset = ((seed as f64) * 0.381_966_011_25) % 1.0;
            voice_f64.set_start_phase(phase_offset);
            let diff = (voice_u64.phase - voice_f64.phase).abs();
            let wrap_diff = diff.min(1.0 - diff);
            assert!(
                wrap_diff < 1.0e-6,
                "seed {seed}: u64 phase {} vs f64 phase {} (diff {wrap_diff})",
                voice_u64.phase,
                voice_f64.phase
            );
        }
    }

    #[cfg(feature = "std")]
    #[test]
    fn test_cc120_all_sound_off_zero_rt_dealloc_and_preserves_voice_pool() {
        use alloc::{sync::Arc, vec};

        use super::super::voices::{LoadingVoice, SampleVoice};

        const SAMPLE_LEN: usize = 256;
        const CH_ONE: u8 = 1;
        const CH_TWO: u8 = 2;
        const CH_ALL: u8 = 0;
        const SAMPLE_RATE: f32 = 48_000.0;

        let mut node = PolySynthNode::new(4);
        node.activate_impl(f64::from(SAMPLE_RATE), 64);

        // Slot 0: sounding OscillatorVoice on channel 1.
        node.voices[0] = Some(PolyVoice::from_oscillator(OscillatorVoice::new(
            PolySynthPatch::Saw,
            440.0,
            0.9,
            SAMPLE_RATE,
        )));
        node.voice_to_channel[0] = CH_ONE;
        node.voice_to_note[0] = Some((CH_ONE, 69));

        // Slot 1: sounding OscillatorVoice on channel 2 (must survive ch=1 CC 120).
        node.voices[1] = Some(PolyVoice::from_oscillator(OscillatorVoice::new(
            PolySynthPatch::Saw,
            523.25,
            0.9,
            SAMPLE_RATE,
        )));
        node.voice_to_channel[1] = CH_TWO;
        node.voice_to_note[1] = Some((CH_TWO, 72));

        // Slot 2: SampleVoice holding a unique Arc<Vec<f32>> (`strong_count == 1`);
        // dropping `self.voices[2] = None` would deallocate inside `RealTimeGuard` and panic!
        let sample_arc = Arc::new(vec![0.5_f32; SAMPLE_LEN]);
        let sample_weak = Arc::downgrade(&sample_arc);
        node.voices[2] = Some(PolyVoice::Sample(SampleVoice::new(sample_arc)));
        node.voice_to_channel[2] = CH_ONE;
        node.voice_to_note[2] = Some((CH_ONE, 60));

        // Slot 3: LoadingVoice holding a loaded unique Arc<Vec<f32>> (`strong_count == 1`).
        let loaded_arc = Arc::new(vec![0.25_f32; SAMPLE_LEN]);
        let loaded_weak = Arc::downgrade(&loaded_arc);
        let mut loading_loaded = LoadingVoice::new(PolySynthPatch::Jump);
        loading_loaded.receive_sample(PolySynthPatch::Jump, loaded_arc);
        node.voices[3] = Some(PolyVoice::Loading(loading_loaded));
        node.voice_to_channel[3] = CH_ONE;
        node.voice_to_note[3] = Some((CH_ONE, 62));

        // Slot 4: Unloaded LoadingVoice in headroom (verify repeated CC 120 does not panic/overflow).
        node.voices[4] = Some(PolyVoice::Loading(LoadingVoice::new(PolySynthPatch::Fire)));
        node.voice_to_channel[4] = CH_ALL;
        node.voice_to_note[4] = None;

        let expected_slot_count = node.voices.len();

        // Dispatch CC 120 under `RealTimeGuard`: AuditAllocator panics on ANY alloc or dealloc.
        {
            let _rt_guard = crate::safety::RealTimeGuard::new();
            node.dispatch_midi_event(
                TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::ControlChange {
                        channel: CH_ONE,
                        controller: crate::dsp::sub_block_slicer::MIDI_CC_ALL_SOUND_OFF,
                        value: 0.0,
                    },
                },
                0.0,
            );
            assert!(node.voices[0].as_ref().is_some_and(PolyVoice::is_finished));
            assert!(node.voices[1].as_ref().is_some_and(|v| !v.is_finished()));
            assert!(node.voices[2].as_ref().is_some_and(PolyVoice::is_finished));
            assert!(node.voices[3].as_ref().is_some_and(PolyVoice::is_finished));

            // Global CC 120 twice: silences ch 2 in place without dropping Arcs or overflowing.
            for _ in 0..2 {
                node.dispatch_midi_event(
                    TimedMidiEvent {
                        timing: 0,
                        event: MidiEvent::ControlChange {
                            channel: CH_ALL,
                            controller: crate::dsp::sub_block_slicer::MIDI_CC_ALL_SOUND_OFF,
                            value: 0.0,
                        },
                    },
                    0.0,
                );
            }
            assert!(node.voices[1].as_ref().is_some_and(PolyVoice::is_finished));
        }

        assert_eq!(node.voices.len(), expected_slot_count);
        assert!(
            node.voices.iter().all(Option::is_some),
            "CC 120 must keep all reserved voice pool slots allocated (no `None` teardown)"
        );
        assert_eq!(
            sample_weak.strong_count(),
            1,
            "SampleVoice Arc must NOT be dropped on RT thread during CC 120"
        );
        assert_eq!(
            loaded_weak.strong_count(),
            1,
            "LoadingVoice inner SampleVoice Arc must NOT be dropped on RT thread during CC 120"
        );
    }

    #[test]
    fn repeated_supersaw_note_triggers_decorrelate_relative_unison_phases() {
        const SR_HZ: f64 = 48_000.0;
        const B4_MIDI: u8 = 71;
        const VELOCITY: f32 = 0.92;
        const TEST_UNISON: f32 = 0.86;
        const TEST_SPREAD: f32 = 0.65;
        const FRAMES: usize = 256;
        const MIN_RMS_DIFF: f32 = 0.04;

        let mut node = PolySynthNode::new(8);
        node.activate_impl(SR_HZ, FRAMES);
        node.state.unison = TEST_UNISON;
        node.state.stereo_spread = TEST_SPREAD;
        node.state.slop = 0.0;
        node.state.attack = 0.001;
        node.state.release = 0.002;
        node.waveform = PolySynthPatch::Supersaw.to_f32();
        node.state.channel_map[0] = Some(PolySynthPatch::Supersaw);

        let render_hit = |synth: &mut PolySynthNode| -> Vec<f32> {
            synth.all_sound_off(0);
            synth.dispatch_midi_event(
                TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note: B4_MIDI,
                        velocity: VELOCITY,
                    },
                },
                PolySynthPatch::Supersaw.to_f32(),
            );
            let mut out = vec![0.0_f32; FRAMES * 2];
            let ctx = crate::graph::ProcessContext {
                sample_rate: SR_HZ,
                ..Default::default()
            };
            if let Some(voice) = &mut synth.voices[0] {
                voice.process(&mut out, 0, &ctx, 0);
            }
            out
        };

        let hit_a = render_hit(&mut node);
        let hit_b = render_hit(&mut node);
        let diff_rms = (hit_a
            .iter()
            .zip(&hit_b)
            .map(|(a, b)| (a - b) * (a - b))
            .sum::<f32>()
            / hit_a.len() as f32)
            .sqrt();
        assert!(
            diff_rms >= MIN_RMS_DIFF,
            "sequential #supersaw retriggers must decorrelate relative unison phases (avoiding static ringtone comb attacks); diff_rms={diff_rms:.5}"
        );
    }
}
