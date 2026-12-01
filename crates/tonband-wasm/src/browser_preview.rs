//! Pre-allocated, zero-allocation non-mutating Browser Instrument Preview engine (`M41.10b`).
//!
//! Renders real analog drum synthesis ([`DrumMachineNode`]), polyphonic subtractive/acid/pluck/pad
//! synthesis ([`PolySynthNode`]), and 4-operator FM electric-piano/bell synthesis ([`FmSynthNode`])
//! whenever the user auditions an un-spawned catalog instrument or preset in the Left Browser,
//! without mutating the active `.vs` script or existing `AudioGraph` tracks.

use audio_engine::{
    buffer_pool::AudioBufferPool,
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataValue, ProcessContext, node::GraphNode},
    modules::{
        drum_machine::DrumMachineNode,
        fm::FmSynthNode,
        poly_synth::{PolySynthNode, PolySynthPatch},
    },
};

use crate::{
    constants::{
        DRUM_AUDITION_TAIL_SECS, GM_NOTE_CLAP, GM_NOTE_CLOSED_HAT, GM_NOTE_KICK, GM_NOTE_LOW_TOM,
        GM_NOTE_OPEN_HAT, GM_NOTE_RIDE, GM_NOTE_SNARE, MAX_NOTE_DURATION_SECS,
        MAX_WORKLET_PLANAR_FRAMES, MIDI_CC_ALL_NOTES_OFF, MIN_AUDITION_VELOCITY,
        MIN_NOTE_DURATION_FRAMES, MIN_NOTE_DURATION_SECS, STEREO_CHANNEL_COUNT,
    },
    node_lookup::parse_note_name_to_midi,
    param_intern::contains_ascii_case_insensitive,
};

const GM_NOTE_COWBELL: u8 = 56;
const DRUM_MIDI_CHANNEL: u8 = 9;
const SYNTH_MIDI_CHANNEL: u8 = 0;
const PREVIEW_POLY_VOICES: usize = 8;
const MAX_PENDING_PREVIEW_RELEASES: usize = 8;
const PREVIEW_WARM_POOL_BUFFERS: usize = 64;
const WARMUP_BLOCK_FRAMES: usize = MAX_WORKLET_PLANAR_FRAMES;
const PREVIEW_MASTER_GAIN: f32 = 0.78;
const RELEASE_TAIL_SECS: f32 = 0.35;

/// Active synthesis engine driving a browser preview note.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewVoiceEngine {
    Drum,
    Poly,
    Fm,
}

/// Strongly-typed browser preview instrument archetype.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserPreviewArchetype {
    Kick,
    Snare,
    Clap,
    HatClosed,
    HatOpen,
    Tom,
    Rim,
    Cowbell,
    Cymbal,
    AcidBass,
    SubBass,
    FmSynth,
    ElectricKeys,
    Pluck,
    PolyPad,
}

impl BrowserPreviewArchetype {
    /// Classifies a browser catalog `moduleType`, `id`, or drum slug into a [`Self`] (`0` allocs).
    #[must_use]
    pub fn from_slug(raw: &str) -> Self {
        let s = raw.trim();
        if contains_ascii_case_insensitive(s, "clap")
            && !contains_ascii_case_insensitive(s, "vibevy_clap")
            && !contains_ascii_case_insensitive(s, "clap_plugin")
            && !contains_ascii_case_insensitive(s, "clapplugin")
            && !contains_ascii_case_insensitive(s, ".clap")
        {
            return Self::Clap;
        }
        if contains_ascii_case_insensitive(s, "cowbell") || s.eq_ignore_ascii_case("cb") {
            return Self::Cowbell;
        }
        if contains_ascii_case_insensitive(s, "rim") {
            return Self::Rim;
        }
        if contains_ascii_case_insensitive(s, "open")
            && (contains_ascii_case_insensitive(s, "hat")
                || contains_ascii_case_insensitive(s, "hh"))
            || s.eq_ignore_ascii_case("oh")
            || s.eq_ignore_ascii_case("hat_open")
        {
            return Self::HatOpen;
        }
        if contains_ascii_case_insensitive(s, "hat")
            || contains_ascii_case_insensitive(s, "hh")
            || s.eq_ignore_ascii_case("ch")
        {
            return Self::HatClosed;
        }
        if contains_ascii_case_insensitive(s, "cymbal")
            || contains_ascii_case_insensitive(s, "ride")
            || contains_ascii_case_insensitive(s, "crash")
        {
            return Self::Cymbal;
        }
        if contains_ascii_case_insensitive(s, "snare")
            || s.eq_ignore_ascii_case("sd")
            || contains_ascii_case_insensitive(s, "studio_drum_kit")
        {
            return Self::Snare;
        }
        if contains_ascii_case_insensitive(s, "tom") || contains_ascii_case_insensitive(s, "perc") {
            return Self::Tom;
        }
        if contains_ascii_case_insensitive(s, "kick")
            || s.eq_ignore_ascii_case("bd")
            || contains_ascii_case_insensitive(s, "drum")
            || contains_ascii_case_insensitive(s, "kit")
        {
            return Self::Kick;
        }
        if contains_ascii_case_insensitive(s, "acid")
            || contains_ascii_case_insensitive(s, "mono")
            || contains_ascii_case_insensitive(s, "303")
        {
            return Self::AcidBass;
        }
        if contains_ascii_case_insensitive(s, "sub")
            || contains_ascii_case_insensitive(s, "reese")
            || contains_ascii_case_insensitive(s, "bass")
        {
            return Self::SubBass;
        }
        if contains_ascii_case_insensitive(s, "tine")
            || contains_ascii_case_insensitive(s, "rhodes")
            || contains_ascii_case_insensitive(s, "wurli")
            || contains_ascii_case_insensitive(s, "velvet")
        {
            return Self::ElectricKeys;
        }
        if contains_ascii_case_insensitive(s, "fm") || contains_ascii_case_insensitive(s, "bell") {
            return Self::FmSynth;
        }
        if contains_ascii_case_insensitive(s, "pluck")
            || contains_ascii_case_insensitive(s, "waveguide")
            || contains_ascii_case_insensitive(s, "karplus")
            || contains_ascii_case_insensitive(s, "modal")
            || contains_ascii_case_insensitive(s, "clav")
            || contains_ascii_case_insensitive(s, "piano")
            || contains_ascii_case_insensitive(s, "harp")
            || contains_ascii_case_insensitive(s, "guitar")
        {
            return Self::Pluck;
        }
        Self::PolyPad
    }

    #[must_use]
    pub const fn drum_midi_note(self) -> Option<u8> {
        match self {
            Self::Kick => Some(GM_NOTE_KICK),
            Self::Snare => Some(GM_NOTE_SNARE),
            Self::Clap => Some(GM_NOTE_CLAP),
            Self::HatClosed => Some(GM_NOTE_CLOSED_HAT),
            Self::HatOpen => Some(GM_NOTE_OPEN_HAT),
            Self::Tom => Some(GM_NOTE_LOW_TOM),
            Self::Rim | Self::Cowbell => Some(GM_NOTE_COWBELL),
            Self::Cymbal => Some(GM_NOTE_RIDE),
            Self::AcidBass
            | Self::SubBass
            | Self::FmSynth
            | Self::ElectricKeys
            | Self::Pluck
            | Self::PolyPad => None,
        }
    }
}

/// Returns `true` when `raw` names a browser module/preset slug rather than a plain waveform hint.
#[must_use]
pub fn is_explicit_browser_instrument_slug(raw: &str) -> bool {
    let s = raw.trim();
    if s.is_empty() {
        return false;
    }
    !(s.eq_ignore_ascii_case("saw")
        || s.eq_ignore_ascii_case("sawtooth")
        || s.eq_ignore_ascii_case("sine")
        || s.eq_ignore_ascii_case("square")
        || s.eq_ignore_ascii_case("triangle")
        || s.eq_ignore_ascii_case("tri")
        || s.eq_ignore_ascii_case("pulse"))
}

/// Returns `true` when `raw` names a browser drum module/preset slug (e.g. `clapsynth`, `kicksynth`)
/// rather than a canonical pad role (`kick`, `snare`, `clap`, `hat`, `open_hat`, `tom`, `ride`).
#[must_use]
pub fn is_explicit_browser_drum_slug(raw: &str) -> bool {
    let s = raw.trim();
    if s.is_empty() {
        return false;
    }
    !(s.eq_ignore_ascii_case("kick")
        || s.eq_ignore_ascii_case("snare")
        || s.eq_ignore_ascii_case("clap")
        || s.eq_ignore_ascii_case("hat")
        || s.eq_ignore_ascii_case("hat_closed")
        || s.eq_ignore_ascii_case("open_hat")
        || s.eq_ignore_ascii_case("hat_open")
        || s.eq_ignore_ascii_case("tom")
        || s.eq_ignore_ascii_case("perc")
        || s.eq_ignore_ascii_case("ride"))
}

#[derive(Debug, Clone, Copy)]
struct PendingPreviewRelease {
    engine: PreviewVoiceEngine,
    note: u8,
    remaining_frames: usize,
}

/// Pre-allocated, zero-RT-allocation DSP preview bank owned by [`crate::WasmAudioRuntime`].
pub struct BrowserPreviewEngine {
    drum_node: DrumMachineNode,
    poly_node: PolySynthNode,
    fm_node: FmSynthNode,
    pool: AudioBufferPool,
    pending_releases: [Option<PendingPreviewRelease>; MAX_PENDING_PREVIEW_RELEASES],
    drum_frames_remaining: usize,
    poly_frames_remaining: usize,
    fm_frames_remaining: usize,
    sample_rate: f32,
}

impl core::fmt::Debug for BrowserPreviewEngine {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("BrowserPreviewEngine")
            .field("drum_frames_remaining", &self.drum_frames_remaining)
            .field("poly_frames_remaining", &self.poly_frames_remaining)
            .field("fm_frames_remaining", &self.fm_frames_remaining)
            .finish_non_exhaustive()
    }
}

impl BrowserPreviewEngine {
    /// Pre-allocates and warms all 3 preview synthesis engines and pooled stereo buffers off-RT.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let sr_f64 = f64::from(sample_rate.max(8_000.0));
        let mut pool = AudioBufferPool::new();
        pool.ensure_warm(PREVIEW_WARM_POOL_BUFFERS);

        let mut drum_node = DrumMachineNode::new();
        drum_node.activate(sr_f64, MAX_WORKLET_PLANAR_FRAMES);
        drum_node.set_parameter("gain", DataValue::Control(0.92));

        let mut poly_node = PolySynthNode::new(PREVIEW_POLY_VOICES);
        poly_node.activate(sr_f64, MAX_WORKLET_PLANAR_FRAMES);

        let mut fm_node = FmSynthNode::new(PREVIEW_POLY_VOICES);
        fm_node.activate(sr_f64, MAX_WORKLET_PLANAR_FRAMES);

        let warm_ctx = ProcessContext::new(sample_rate, STEREO_CHANNEL_COUNT, u64::MAX);
        for &note in &[
            GM_NOTE_KICK,
            GM_NOTE_SNARE,
            GM_NOTE_CLAP,
            GM_NOTE_CLOSED_HAT,
            GM_NOTE_OPEN_HAT,
            GM_NOTE_LOW_TOM,
            GM_NOTE_COWBELL,
            GM_NOTE_RIDE,
        ] {
            drum_node.handle_midi_event(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: DRUM_MIDI_CHANNEL,
                    note,
                    velocity: 0.8,
                },
            });
        }
        let b_drum = drum_node.process_buffer(
            pool.get_data_batch(1),
            WARMUP_BLOCK_FRAMES,
            &mut pool,
            &warm_ctx,
        );
        b_drum.return_to_pool(&mut pool);
        drum_node.reset();

        for v in 0..PREVIEW_POLY_VOICES {
            let note = 48_u8.saturating_add(v as u8);
            poly_node.handle_midi_event(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: SYNTH_MIDI_CHANNEL,
                    note,
                    velocity: 0.8,
                },
            });
            fm_node.handle_midi_event(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: SYNTH_MIDI_CHANNEL,
                    note,
                    velocity: 0.8,
                },
            });
        }
        let b_poly = poly_node.process_buffer(
            pool.get_data_batch(1),
            WARMUP_BLOCK_FRAMES,
            &mut pool,
            &warm_ctx,
        );
        b_poly.return_to_pool(&mut pool);
        let b_fm = fm_node.process_buffer(
            pool.get_data_batch(1),
            WARMUP_BLOCK_FRAMES,
            &mut pool,
            &warm_ctx,
        );
        b_fm.return_to_pool(&mut pool);

        let mut engine = Self {
            drum_node,
            poly_node,
            fm_node,
            pool,
            pending_releases: [None; MAX_PENDING_PREVIEW_RELEASES],
            drum_frames_remaining: 0,
            poly_frames_remaining: 0,
            fm_frames_remaining: 0,
            sample_rate,
        };
        engine.silence_all();
        engine.poly_node.reset();
        engine.fm_node.reset();
        engine
    }

    #[inline]
    #[must_use]
    pub const fn is_active(&self) -> bool {
        self.drum_frames_remaining > 0
            || self.poly_frames_remaining > 0
            || self.fm_frames_remaining > 0
    }

    #[inline]
    #[must_use]
    pub fn max_remaining_frames(&self) -> usize {
        self.drum_frames_remaining
            .max(self.poly_frames_remaining)
            .max(self.fm_frames_remaining)
    }

    /// Triggers an un-spawned browser drum hit (`0` heap allocations).
    pub fn trigger_drum(&mut self, drum_slug: &str, velocity: f32) -> usize {
        let archetype = BrowserPreviewArchetype::from_slug(drum_slug);
        if matches!(archetype, BrowserPreviewArchetype::Rim) {
            self.drum_node
                .set_parameter("pad7_pitch", DataValue::Control(1_650.0));
            self.drum_node
                .set_parameter("pad7_decay", DataValue::Control(0.038));
        } else if matches!(archetype, BrowserPreviewArchetype::Cowbell) {
            self.drum_node
                .set_parameter("pad7_pitch", DataValue::Control(540.0));
            self.drum_node
                .set_parameter("pad7_decay", DataValue::Control(0.26));
        }
        let note = archetype.drum_midi_note().unwrap_or(GM_NOTE_KICK);
        let vel = velocity.clamp(MIN_AUDITION_VELOCITY, 1.0);
        self.drum_node.handle_midi_event(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: DRUM_MIDI_CHANNEL,
                note,
                velocity: vel,
            },
        });
        let tail = (self.sample_rate * DRUM_AUDITION_TAIL_SECS).round() as usize;
        self.drum_frames_remaining = self.drum_frames_remaining.max(tail);
        tail
    }

    /// Triggers an un-spawned browser instrument or drum archetype (`0` heap allocations).
    pub fn trigger_archetype(
        &mut self,
        slug: &str,
        note_name: &str,
        duration_sec: f32,
        velocity: f32,
    ) -> usize {
        let archetype = BrowserPreviewArchetype::from_slug(slug);
        match archetype {
            BrowserPreviewArchetype::Kick
            | BrowserPreviewArchetype::Snare
            | BrowserPreviewArchetype::Clap
            | BrowserPreviewArchetype::HatClosed
            | BrowserPreviewArchetype::HatOpen
            | BrowserPreviewArchetype::Tom
            | BrowserPreviewArchetype::Rim
            | BrowserPreviewArchetype::Cowbell
            | BrowserPreviewArchetype::Cymbal => self.trigger_drum(slug, velocity),
            BrowserPreviewArchetype::FmSynth | BrowserPreviewArchetype::ElectricKeys => {
                let midi_note = parse_note_name_to_midi(note_name);
                let vel = velocity.clamp(MIN_AUDITION_VELOCITY, 1.0);
                let dur_frames = ((duration_sec
                    .clamp(MIN_NOTE_DURATION_SECS, MAX_NOTE_DURATION_SECS)
                    * self.sample_rate)
                    .round() as usize)
                    .max(MIN_NOTE_DURATION_FRAMES);
                let tail_frames =
                    dur_frames + ((self.sample_rate * RELEASE_TAIL_SECS).round() as usize);
                self.configure_fm_patch(archetype);
                self.release_existing_note_in_place(PreviewVoiceEngine::Fm, midi_note);
                self.fm_node.handle_midi_event(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: SYNTH_MIDI_CHANNEL,
                        note: midi_note,
                        velocity: vel,
                    },
                });
                self.enqueue_release(PreviewVoiceEngine::Fm, midi_note, dur_frames);
                self.fm_frames_remaining = self.fm_frames_remaining.max(tail_frames);
                tail_frames
            }
            BrowserPreviewArchetype::AcidBass
            | BrowserPreviewArchetype::SubBass
            | BrowserPreviewArchetype::Pluck
            | BrowserPreviewArchetype::PolyPad => {
                let midi_note = parse_note_name_to_midi(note_name);
                let vel = velocity.clamp(MIN_AUDITION_VELOCITY, 1.0);
                let dur_frames = ((duration_sec
                    .clamp(MIN_NOTE_DURATION_SECS, MAX_NOTE_DURATION_SECS)
                    * self.sample_rate)
                    .round() as usize)
                    .max(MIN_NOTE_DURATION_FRAMES);
                let tail_frames =
                    dur_frames + ((self.sample_rate * RELEASE_TAIL_SECS).round() as usize);
                self.configure_poly_patch(archetype);
                self.release_existing_note_in_place(PreviewVoiceEngine::Poly, midi_note);
                self.poly_node.handle_midi_event(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: SYNTH_MIDI_CHANNEL,
                        note: midi_note,
                        velocity: vel,
                    },
                });
                self.enqueue_release(PreviewVoiceEngine::Poly, midi_note, dur_frames);
                self.poly_frames_remaining = self.poly_frames_remaining.max(tail_frames);
                tail_frames
            }
        }
    }

    /// Releases a held preview note across `Poly` and `Fm` preview voices (`0` heap allocations).
    pub fn release_note(&mut self, midi_note: u8) -> bool {
        let mut released = false;
        for idx in 0..MAX_PENDING_PREVIEW_RELEASES {
            if let Some(entry) = self.pending_releases[idx]
                && entry.note == midi_note
            {
                self.pending_releases[idx] = None;
                self.send_note_off(entry.engine, midi_note, 0);
                released = true;
            }
        }
        released
    }

    /// Immediately silences all preview voices (`0` heap allocations).
    pub fn silence_all(&mut self) {
        self.pending_releases = [None; MAX_PENDING_PREVIEW_RELEASES];
        self.drum_frames_remaining = 0;
        self.poly_frames_remaining = 0;
        self.fm_frames_remaining = 0;
        let cc_off = TimedMidiEvent {
            timing: 0,
            event: MidiEvent::ControlChange {
                channel: SYNTH_MIDI_CHANNEL,
                controller: MIDI_CC_ALL_NOTES_OFF,
                value: 0.0,
            },
        };
        self.poly_node.handle_midi_event(cc_off);
        self.fm_node.handle_midi_event(cc_off);
        self.drum_node.reset();
    }

    /// Renders active preview voices and mixes them into planar stereo slices (`0` RT allocs).
    pub fn mix_stereo_block(&mut self, left_out: &mut [f32], right_out: &mut [f32]) {
        if !self.is_active() {
            return;
        }
        let frames = left_out
            .len()
            .min(right_out.len())
            .min(MAX_WORKLET_PLANAR_FRAMES);
        if frames == 0 {
            return;
        }
        self.advance_releases(frames);
        let ctx = ProcessContext::new(self.sample_rate, STEREO_CHANNEL_COUNT, u64::MAX);

        if self.drum_frames_remaining > 0 {
            let in_batch = self.pool.get_data_batch(1);
            let out_batch = self
                .drum_node
                .process_buffer(in_batch, frames, &mut self.pool, &ctx);
            mix_first_audio_output(&out_batch, left_out, right_out, frames);
            out_batch.return_to_pool(&mut self.pool);
            self.drum_frames_remaining = self.drum_frames_remaining.saturating_sub(frames);
        }
        if self.poly_frames_remaining > 0 {
            let in_batch = self.pool.get_data_batch(1);
            let out_batch = self
                .poly_node
                .process_buffer(in_batch, frames, &mut self.pool, &ctx);
            mix_first_audio_output(&out_batch, left_out, right_out, frames);
            out_batch.return_to_pool(&mut self.pool);
            self.poly_frames_remaining = self.poly_frames_remaining.saturating_sub(frames);
        }
        if self.fm_frames_remaining > 0 {
            let in_batch = self.pool.get_data_batch(1);
            let out_batch = self
                .fm_node
                .process_buffer(in_batch, frames, &mut self.pool, &ctx);
            mix_first_audio_output(&out_batch, left_out, right_out, frames);
            out_batch.return_to_pool(&mut self.pool);
            self.fm_frames_remaining = self.fm_frames_remaining.saturating_sub(frames);
        }
    }

    const fn configure_poly_patch(&mut self, archetype: BrowserPreviewArchetype) {
        let (patch, cutoff, res, env_amt, attack, decay, sustain, release, unison) = match archetype
        {
            BrowserPreviewArchetype::AcidBass => (
                PolySynthPatch::Saw,
                1_150.0_f32,
                0.72_f32,
                0.65_f32,
                0.003_f32,
                0.18_f32,
                0.22_f32,
                0.12_f32,
                1.0_f32,
            ),
            BrowserPreviewArchetype::SubBass => (
                PolySynthPatch::Sine,
                380.0,
                0.12,
                0.15,
                0.006,
                0.24,
                0.78,
                0.14,
                1.0,
            ),
            BrowserPreviewArchetype::Pluck => (
                PolySynthPatch::Pulse,
                4_200.0,
                0.24,
                0.55,
                0.002,
                0.22,
                0.12,
                0.18,
                2.0,
            ),
            _ => (
                PolySynthPatch::Saw,
                3_600.0,
                0.20,
                0.25,
                0.012,
                0.30,
                0.72,
                0.22,
                3.0,
            ),
        };
        self.poly_node.state.channel_map[0] = Some(patch);
        self.poly_node.cutoff = cutoff;
        self.poly_node.state.cutoff = cutoff;
        self.poly_node.resonance = res;
        self.poly_node.state.resonance = res;
        self.poly_node.state.filter_env_amount = env_amt;
        self.poly_node.attack = attack;
        self.poly_node.state.attack = attack;
        self.poly_node.decay = decay;
        self.poly_node.state.decay = decay;
        self.poly_node.sustain = sustain;
        self.poly_node.state.sustain = sustain;
        self.poly_node.release = release;
        self.poly_node.state.release = release;
        self.poly_node.state.unison = unison;
    }

    const fn configure_fm_patch(&mut self, archetype: BrowserPreviewArchetype) {
        self.fm_node.op1_ratio = 1.0;
        if matches!(archetype, BrowserPreviewArchetype::ElectricKeys) {
            self.fm_node.op1_level = 0.88;
            self.fm_node.op2_ratio = 3.0;
            self.fm_node.op2_level = 0.36;
            self.fm_node.feedback = 0.10;
            self.fm_node.cutoff = 4_800.0;
            self.fm_node.op1_decay = 0.45;
            self.fm_node.op1_sustain = 0.35;
            self.fm_node.op1_release = 0.22;
        } else {
            self.fm_node.op1_level = 0.90;
            self.fm_node.op2_ratio = 2.0;
            self.fm_node.op2_level = 0.68;
            self.fm_node.feedback = 0.32;
            self.fm_node.cutoff = 9_800.0;
            self.fm_node.op1_decay = 0.35;
            self.fm_node.op1_sustain = 0.45;
            self.fm_node.op1_release = 0.20;
        }
    }

    fn release_existing_note_in_place(&mut self, engine: PreviewVoiceEngine, note: u8) {
        for idx in 0..MAX_PENDING_PREVIEW_RELEASES {
            if let Some(entry) = self.pending_releases[idx]
                && entry.engine == engine
                && entry.note == note
            {
                self.pending_releases[idx] = None;
                self.send_note_off(engine, note, 0);
            }
        }
    }

    fn enqueue_release(&mut self, engine: PreviewVoiceEngine, note: u8, remaining_frames: usize) {
        if let Some(empty_slot) = self.pending_releases.iter_mut().find(|s| s.is_none()) {
            *empty_slot = Some(PendingPreviewRelease {
                engine,
                note,
                remaining_frames,
            });
            return;
        }
        if let Some(evicted) = self.pending_releases[0].take() {
            self.send_note_off(evicted.engine, evicted.note, 0);
        }
        self.pending_releases[0] = Some(PendingPreviewRelease {
            engine,
            note,
            remaining_frames,
        });
    }

    fn advance_releases(&mut self, block_frames: usize) {
        let mut expired: [Option<(PreviewVoiceEngine, u8, u32)>; MAX_PENDING_PREVIEW_RELEASES] =
            [None; MAX_PENDING_PREVIEW_RELEASES];
        let mut exp_len = 0usize;
        for slot in &mut self.pending_releases {
            if let Some(ref mut entry) = *slot {
                if entry.remaining_frames <= block_frames {
                    let timing = entry.remaining_frames.min(block_frames.saturating_sub(1)) as u32;
                    expired[exp_len] = Some((entry.engine, entry.note, timing));
                    exp_len += 1;
                    *slot = None;
                } else {
                    entry.remaining_frames -= block_frames;
                }
            }
        }
        for item in expired.iter().take(exp_len).flatten() {
            self.send_note_off(item.0, item.1, item.2);
        }
    }

    fn send_note_off(&mut self, engine: PreviewVoiceEngine, note: u8, timing: u32) {
        let ev = TimedMidiEvent {
            timing,
            event: MidiEvent::NoteOff {
                channel: SYNTH_MIDI_CHANNEL,
                note,
                velocity: 0.0,
            },
        };
        match engine {
            PreviewVoiceEngine::Poly => self.poly_node.handle_midi_event(ev),
            PreviewVoiceEngine::Fm => self.fm_node.handle_midi_event(ev),
            PreviewVoiceEngine::Drum => {}
        }
    }
}

#[inline]
fn mix_first_audio_output(
    out_batch: &audio_engine::graph::DataBatch,
    left_out: &mut [f32],
    right_out: &mut [f32],
    frames: usize,
) {
    let Some(audio) = out_batch.first().and_then(DataValue::as_audio) else {
        return;
    };
    if audio.silent || audio.gain == 0.0 || !audio.gain.is_finite() {
        return;
    }
    let ch = audio.channels().max(1);
    let raw = audio.as_raw();
    let gain = audio.gain * PREVIEW_MASTER_GAIN;
    let avail_frames = (raw.len() / ch).min(frames);
    for i in 0..avail_frames {
        let base = i * ch;
        let sl = raw[base];
        let sr = raw[base + (ch - 1).min(1)];
        if sl.is_finite() {
            left_out[i] = (left_out[i] + sl * gain).clamp(-1.0, 1.0);
        }
        if sr.is_finite() {
            right_out[i] = (right_out[i] + sr * gain).clamp(-1.0, 1.0);
        }
    }
}
