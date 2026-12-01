//! Transport `Stop`/`Pause`/`Seek` voice silencing (`CC 123` + `GraphMessage::HardStop`),
//! live `Seek` spanning-clip retriggering, paused-transport MIDI/slice/sample/instrument-preview
//! auditioning, and extended stereo/LUFS/per-track meter extraction (`M41.4`, `M41.10b`).

mod param_routing;

use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use audio_engine::{
    AudioCommand, MidiEvent, NodeId, RealtimeAudioDriver, TimedMidiEvent, graph::GraphMessage,
    realtime::RealtimeAudioCommand, telemetry::MeterTelemetrySnapshot,
};
use serde::Deserialize;
use tona_studio_core::StudioCore;
use tonalang::{
    evaluator::routing_graph::is_generator_module,
    types::{
        ScheduledEvent,
        constants::{
            EVENT_NOTE_ON, MODULE_AUDIO_CLIP, MODULE_DRUM_MACHINE, MODULE_GRANULAR,
            MODULE_POLY_SYNTH, MODULE_SAMPLER, MODULE_WAVETABLE, PARAM_DURATION_BEATS,
        },
    },
};
use tracing::warn;

pub(super) use self::param_routing::{ExtendedMeterFields, extract_extended_meter_fields};
use self::param_routing::{
    apply_live_node_parameter_to_driver, classify_native_preview_slug,
    ensure_native_preview_voices_mounted, resolve_target_generator_node,
};
use super::{
    audio_sync::{NativeScheduledSequence, SCHEDULED_SEQUENCE, sync_compiled_graph_to_driver},
    calibration_tone::CalibrationTestToneControl,
    sequence_playback::{
        SAMPLER_MELODIC_ROOT_NOTE, SAMPLER_SLICE_BASE_NOTE, dispatch_note_on_or_chord,
        evaluate_continuous_curves_and_glides, resolve_project_or_runtime_sample_path,
    },
};

/// MIDI CC 123 (All Notes Off) broadcast across all 16 MIDI channels on transport stop/seek.
const MIDI_CC_ALL_NOTES_OFF: u8 = 123;
/// Number of standard MIDI channels (`0..16`).
const MIDI_CHANNEL_COUNT: u8 = 16;
/// Default audition note duration in milliseconds when unspecified (`350 ms`).
const DEFAULT_AUDITION_DURATION_MS: f64 = 350.0;
/// Default browser instrument preview duration in seconds when unspecified (`500 ms`).
const DEFAULT_PREVIEW_INSTRUMENT_SECS: f64 = 0.5;
/// Minimum audition duration in seconds (`10 ms`).
const MIN_AUDITION_DURATION_SECS: f64 = 0.01;
/// Maximum audition duration in seconds (`16 s`).
const MAX_AUDITION_DURATION_SECS: f64 = 16.0;
/// Maximum non-mutating browser sample preview duration in seconds (`4.0 s`).
const MAX_PREVIEW_DURATION_SECS: f64 = 4.0;
/// Post-NoteOff release tail keepalive window while transport is paused (`500 ms`).
const PAUSED_AUDITION_RELEASE_TAIL: Duration = Duration::from_millis(500);
/// Dedicated preview note slot on sampler nodes so browser sample previews never overwrite
/// active slice slots (`36..`) or multi-clip zones (`16..112`).
const SAMPLER_BROWSER_PREVIEW_NOTE: u8 = 126;
/// Minimum beat epsilon for spanning-event detection on live seek.
const SEEK_SPAN_EPSILON_BEATS: f64 = 1.0e-6;
/// Default fallback note duration in beats when scheduled event omits duration.
const DEFAULT_EVENT_DURATION_BEATS: f64 = 0.5;
/// Default fallback chord duration in beats when scheduled event omits duration.
const DEFAULT_CHORD_DURATION_BEATS: f64 = 1.0;
/// Milliseconds per second (`1000.0`).
const MS_PER_SECOND: f64 = 1000.0;

#[derive(Debug, Clone)]
pub(super) enum LiveAuditionRequest {
    NoteOn {
        instrument_id: Option<String>,
        midi_note: u8,
        velocity: f32,
        duration: Duration,
    },
    PreviewInstrument {
        slug: String,
        midi_note: u8,
        velocity: f32,
        duration: Duration,
    },
    NoteOff {
        instrument_id: Option<String>,
        midi_note: u8,
    },
    SampleSlice {
        instrument_id: Option<String>,
        sample_path: Option<String>,
        slice_index: u8,
        velocity: f32,
        duration: Duration,
        preview_only: bool,
    },
    SetNodeParameter {
        node_name: String,
        param_name: String,
        value: f64,
    },
}

#[derive(Debug, Clone, Copy)]
struct PendingAuditionNoteOff {
    node_id: NodeId,
    channel: u8,
    note: u8,
    release_at: Instant,
}

/// Worker-local state for live paused-transport auditioning and latest triple-buffer meters.
#[derive(Debug, Default)]
pub(super) struct NativeLiveAuditionAndMeters {
    pending_note_offs: Vec<PendingAuditionNoteOff>,
    pub(super) paused_tail_until: Option<Instant>,
    pub(super) last_meter_snapshot: Option<MeterTelemetrySnapshot>,
    preview_nodes_spawned: bool,
    preview_wired_compile_epoch: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
struct RawAuditionFields {
    #[serde(default)]
    event_kind: Option<String>,
    #[serde(default, rename = "type")]
    msg_type: Option<String>,
    #[serde(default, alias = "archetype")]
    slug: Option<String>,
    #[serde(default, alias = "track_id", alias = "waveform", alias = "voice_name")]
    instrument_id: Option<String>,
    #[serde(default, alias = "nodeName", alias = "target_id")]
    node_name: Option<String>,
    #[serde(default, alias = "paramName")]
    param_name: Option<String>,
    #[serde(default, alias = "new_value")]
    value: Option<f64>,
    #[serde(default, alias = "midi_note", alias = "midiNote")]
    pitch: Option<i32>,
    #[serde(default, alias = "note", alias = "noteName")]
    note_name: Option<String>,
    #[serde(default)]
    drum_type: Option<String>,
    #[serde(default)]
    velocity: Option<f64>,
    #[serde(default, alias = "durationMs")]
    duration_ms: Option<f64>,
    #[serde(
        default,
        alias = "duration_sec",
        alias = "durationSec",
        alias = "max_duration_sec",
        alias = "maxDurationSec"
    )]
    duration_seconds: Option<f64>,
    #[serde(default, alias = "sample_name", alias = "sampleName", alias = "sample")]
    sample_path: Option<String>,
    #[serde(default, alias = "sliceIndex")]
    slice_index: Option<u32>,
}

#[derive(Debug, Default, Deserialize)]
struct RawAuditionEnvelope {
    #[serde(default)]
    cmd: Option<String>,
    #[serde(default)]
    event: Option<RawAuditionFields>,
    #[serde(flatten)]
    inline: RawAuditionFields,
}

fn parse_midi_pitch(
    pitch: Option<i32>,
    note_name: Option<&str>,
    drum_type: Option<&str>,
) -> Option<u8> {
    if let Some(p) = pitch {
        return Some(p.clamp(0, 127) as u8);
    }
    if let Some(raw_note) = note_name.map(str::trim).filter(|s| !s.is_empty()) {
        return match raw_note.parse::<i32>() {
            Ok(parsed_num) => Some(parsed_num.clamp(0, 127) as u8),
            Err(_not_numeric_midi) => match tonalang::theory::parse_note(raw_note) {
                Some(n) => Some(n.midi.round().clamp(0.0, 127.0) as u8),
                None => Some(tonalang::theory::parse_drum_or_fallback(raw_note)),
            },
        };
    }
    if let Some(raw_drum) = drum_type.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(tonalang::theory::parse_drum_or_fallback(raw_drum));
    }
    None
}

/// Parses raw JSON command bytes into a [`LiveAuditionRequest`] when the command or studio event
/// is a live audition / note-off / sample-preview / instrument-preview / node-parameter action.
#[must_use]
pub(super) fn try_parse_live_audition_request(json_bytes: &[u8]) -> Option<LiveAuditionRequest> {
    let env = match serde_json::from_slice::<RawAuditionEnvelope>(json_bytes) {
        Ok(parsed) => parsed,
        Err(err) => {
            tracing::debug!("Command JSON is not a live audition payload: {err}");
            return None;
        }
    };
    let cmd_str = env.cmd.as_deref().map_or("", str::trim);
    let fields = if cmd_str.eq_ignore_ascii_case("dispatch_studio_event") {
        env.event.as_ref().unwrap_or(&env.inline)
    } else {
        &env.inline
    };
    let kind = if !cmd_str.is_empty() && !cmd_str.eq_ignore_ascii_case("dispatch_studio_event") {
        cmd_str
    } else {
        fields
            .event_kind
            .as_deref()
            .or(fields.msg_type.as_deref())
            .map_or("", str::trim)
    };

    let clean_inst = fields
        .instrument_id
        .as_deref()
        .or(fields.drum_type.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let velocity = fields.velocity.unwrap_or(0.85).clamp(0.05, 1.0) as f32;
    let dur_secs = fields
        .duration_seconds
        .or_else(|| fields.duration_ms.map(|ms| ms / MS_PER_SECOND))
        .unwrap_or(DEFAULT_AUDITION_DURATION_MS / MS_PER_SECOND)
        .clamp(MIN_AUDITION_DURATION_SECS, MAX_AUDITION_DURATION_SECS);

    match kind.to_ascii_lowercase().as_str() {
        "preview_instrument" => {
            let slug = fields
                .slug
                .as_deref()
                .or(clean_inst.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("polysynth")
                .to_string();
            let midi_note = parse_midi_pitch(
                fields.pitch,
                fields.note_name.as_deref(),
                fields.drum_type.as_deref(),
            )
            .unwrap_or(60);
            let preview_dur_secs = fields
                .duration_seconds
                .or_else(|| fields.duration_ms.map(|ms| ms / MS_PER_SECOND))
                .unwrap_or(DEFAULT_PREVIEW_INSTRUMENT_SECS)
                .clamp(MIN_AUDITION_DURATION_SECS, MAX_PREVIEW_DURATION_SECS);
            Some(LiveAuditionRequest::PreviewInstrument {
                slug,
                midi_note,
                velocity,
                duration: Duration::from_secs_f64(preview_dur_secs),
            })
        }
        "audition_note" | "play_note" | "audition_drum" | "play_drum" => {
            let midi_note = parse_midi_pitch(
                fields.pitch,
                fields.note_name.as_deref(),
                fields.drum_type.as_deref(),
            )
            .unwrap_or(60);
            Some(LiveAuditionRequest::NoteOn {
                instrument_id: clean_inst,
                midi_note,
                velocity,
                duration: Duration::from_secs_f64(dur_secs),
            })
        }
        "set_node_parameter" | "set_param" => {
            let node_name = fields
                .node_name
                .as_deref()
                .or(fields.instrument_id.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)?;
            let param_name = fields
                .param_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)?;
            let value = fields.value.filter(|v| v.is_finite())?;
            Some(LiveAuditionRequest::SetNodeParameter {
                node_name,
                param_name,
                value,
            })
        }
        "note_off" => {
            let midi_note = parse_midi_pitch(fields.pitch, fields.note_name.as_deref(), None)?;
            Some(LiveAuditionRequest::NoteOff {
                instrument_id: clean_inst,
                midi_note,
            })
        }
        "audition_sample_slice" | "play_sample_slice" => {
            const DEFAULT_SLICE_INDEX: u8 = 0;
            const MAX_SLICE_INDEX: u32 = 91;
            let slice_index = match fields.slice_index {
                Some(idx) => idx.min(MAX_SLICE_INDEX) as u8,
                None => DEFAULT_SLICE_INDEX,
            };
            let sample_path = fields
                .sample_path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from);
            Some(LiveAuditionRequest::SampleSlice {
                instrument_id: clean_inst,
                sample_path,
                slice_index,
                velocity,
                duration: Duration::from_secs_f64(dur_secs),
                preview_only: false,
            })
        }
        "preview_sample" => {
            let sample_path = fields
                .sample_path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)?;
            let preview_secs = fields
                .duration_seconds
                .unwrap_or(MAX_PREVIEW_DURATION_SECS)
                .clamp(MIN_AUDITION_DURATION_SECS, MAX_PREVIEW_DURATION_SECS);
            Some(LiveAuditionRequest::SampleSlice {
                instrument_id: clean_inst,
                sample_path: Some(sample_path),
                slice_index: 0,
                velocity,
                duration: Duration::from_secs_f64(preview_secs),
                preview_only: true,
            })
        }
        _ => None,
    }
}

fn is_hard_stop_capable_module(canonical_mod: &str) -> bool {
    matches!(
        canonical_mod,
        MODULE_SAMPLER
            | MODULE_AUDIO_CLIP
            | MODULE_GRANULAR
            | MODULE_WAVETABLE
            | MODULE_DRUM_MACHINE
            | "DrumRack"
    ) || is_generator_module(canonical_mod)
}

/// Emits MIDI `CC 123` (All-Notes-Off) across channels `0..16` and `GraphMessage::HardStop`
/// on sampler/clip/generator nodes so sustained synth and sample voices never drone across
/// `Stop`, `Pause`, or `Seek` (`M41.4`).
pub(super) fn silence_all_driver_voices_and_samplers(
    seq: &mut NativeScheduledSequence,
    live_state: &mut NativeLiveAuditionAndMeters,
    audio_driver: &RealtimeAudioDriver,
) {
    live_state.pending_note_offs.clear();
    live_state.paused_tail_until = None;
    seq.active_glides.clear();
    seq.mpe_allocator.reset();

    let all_notes_off: Vec<TimedMidiEvent> = (0..MIDI_CHANNEL_COUNT)
        .map(|channel| TimedMidiEvent {
            timing: 0,
            event: MidiEvent::ControlChange {
                channel,
                controller: MIDI_CC_ALL_NOTES_OFF,
                value: 0.0,
            },
        })
        .collect();

    for (node_name, &node_id) in &seq.name_to_id {
        let is_hard_stop = seq
            .node_types
            .get(node_name)
            .is_some_and(|m| is_hard_stop_capable_module(m));
        if is_hard_stop
            && let Err(err) = audio_driver.send_graph_command(AudioCommand::SendNodeMessage(
                node_id,
                GraphMessage::HardStop,
            ))
        {
            tracing::debug!("Failed sending HardStop to {node_name} ({node_id:?}): {err}");
        }
        if let Err(err) = audio_driver
            .send_graph_command(AudioCommand::InjectMidi(node_id, all_notes_off.clone()))
        {
            tracing::debug!("Failed sending CC 123 All-Notes-Off to {node_name}: {err}");
        }
    }
}

/// Evaluates continuous automation curves at `target_beat` and re-triggers any scheduled
/// audio clips or sustained notes spanning `target_beat` during a live `Seek` (`M41.4`).
pub(super) fn retrigger_spanning_events_on_live_seek(
    seq: &mut NativeScheduledSequence,
    target_beat: f64,
    audio_driver: &RealtimeAudioDriver,
) {
    evaluate_continuous_curves_and_glides(seq, target_beat, audio_driver);
    if target_beat <= SEEK_SPAN_EPSILON_BEATS {
        return;
    }
    let spanning: Vec<ScheduledEvent> = seq
        .events
        .iter()
        .filter(|ev| {
            if ev.time_in_beats >= target_beat - SEEK_SPAN_EPSILON_BEATS {
                return false;
            }
            let is_note = ev.event_type == EVENT_NOTE_ON;
            let is_chord = ev.event_type == tonalang::evaluator::constants::EVENT_PLAY_CHORD
                || ev.event_type == tonalang::evaluator::constants::METHOD_CHORDS;
            if !is_note && !is_chord {
                return false;
            }
            let fallback_dur = if is_chord {
                DEFAULT_CHORD_DURATION_BEATS
            } else {
                DEFAULT_EVENT_DURATION_BEATS
            };
            let dur = ev
                .params
                .get(PARAM_DURATION_BEATS)
                .or_else(|| ev.params.get("duration"))
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(fallback_dur);
            ev.time_in_beats + dur > target_beat + SEEK_SPAN_EPSILON_BEATS
        })
        .cloned()
        .collect();

    for ev in &spanning {
        let Some(&target_node_id) = seq.name_to_id.get(&ev.target_id) else {
            continue;
        };
        let canonical = seq
            .node_types
            .get(&ev.target_id)
            .cloned()
            .unwrap_or_else(|| String::from(MODULE_POLY_SYNTH));
        let elapsed = (target_beat - ev.time_in_beats).max(0.0);
        dispatch_note_on_or_chord(seq, ev, target_node_id, &canonical, elapsed, audio_driver);
    }
}

fn ensure_driver_active_for_paused_audition(
    studio_core: &StudioCore,
    audio_driver: &RealtimeAudioDriver,
) {
    if !studio_core.state().transport.is_playing {
        if let Err(err) =
            audio_driver.send_command(RealtimeAudioCommand::SetMetronomeEnabled(false))
        {
            tracing::debug!("Failed disabling metronome for paused audition: {err}");
        }
        if !audio_driver.is_playing()
            && let Err(err) = audio_driver.play()
        {
            warn!("Failed waking RealtimeAudioDriver for paused audition: {err}");
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct LiveNoteTriggerSpec {
    node_id: NodeId,
    channel: u8,
    eff_note: u8,
    velocity: f32,
    duration: Duration,
    now: Instant,
}

fn trigger_live_note_on_driver(
    studio_core: &StudioCore,
    live_state: &mut NativeLiveAuditionAndMeters,
    audio_driver: &RealtimeAudioDriver,
    spec: LiveNoteTriggerSpec,
) {
    ensure_driver_active_for_paused_audition(studio_core, audio_driver);
    live_state
        .pending_note_offs
        .retain(|p| !(p.node_id == spec.node_id && p.note == spec.eff_note));
    if let Err(err) = audio_driver.send_graph_command(AudioCommand::InjectMidi(
        spec.node_id,
        vec![TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: spec.channel,
                note: spec.eff_note,
                velocity: spec.velocity,
            },
        }],
    )) {
        tracing::debug!("Failed injecting live audition NoteOn: {err}");
        return;
    }
    let release_at = spec.now + spec.duration;
    live_state.pending_note_offs.push(PendingAuditionNoteOff {
        node_id: spec.node_id,
        channel: spec.channel,
        note: spec.eff_note,
        release_at,
    });
    if !studio_core.state().transport.is_playing {
        live_state.paused_tail_until = Some(release_at + PAUSED_AUDITION_RELEASE_TAIL);
    }
}

/// Dispatches a live [`LiveAuditionRequest`] directly to `RealtimeAudioDriver`, waking the DSP
/// callback temporarily even when transport playback is paused (`M41.4`, `M41.10b`).
pub(super) fn handle_live_audition_request(
    studio_core: &StudioCore,
    project_root: Option<&Path>,
    req: LiveAuditionRequest,
    live_state: &mut NativeLiveAuditionAndMeters,
    audio_driver: &RealtimeAudioDriver,
    calibration_control: &Arc<CalibrationTestToneControl>,
) {
    if SCHEDULED_SEQUENCE.with(|c| c.borrow().name_to_id.is_empty()) {
        sync_compiled_graph_to_driver(
            studio_core,
            project_root,
            audio_driver,
            false,
            calibration_control,
        );
    }

    let now = Instant::now();
    match req {
        LiveAuditionRequest::PreviewInstrument {
            slug,
            midi_note,
            velocity,
            duration,
        } => {
            ensure_native_preview_voices_mounted(live_state, audio_driver, calibration_control);
            let (node_id, channel, eff_note) = classify_native_preview_slug(&slug, midi_note);
            trigger_live_note_on_driver(
                studio_core,
                live_state,
                audio_driver,
                LiveNoteTriggerSpec {
                    node_id,
                    channel,
                    eff_note,
                    velocity,
                    duration,
                    now,
                },
            );
        }
        LiveAuditionRequest::NoteOn {
            instrument_id,
            midi_note,
            velocity,
            duration,
        } => {
            let target_opt = SCHEDULED_SEQUENCE.with(|c| {
                resolve_target_generator_node(&c.borrow(), instrument_id.as_deref(), false)
            });
            let (node_id, channel, eff_note) = if let Some(tid) = target_opt {
                (tid, 0_u8, midi_note)
            } else {
                ensure_native_preview_voices_mounted(live_state, audio_driver, calibration_control);
                classify_native_preview_slug(
                    instrument_id.as_deref().unwrap_or("polysynth"),
                    midi_note,
                )
            };
            trigger_live_note_on_driver(
                studio_core,
                live_state,
                audio_driver,
                LiveNoteTriggerSpec {
                    node_id,
                    channel,
                    eff_note,
                    velocity,
                    duration,
                    now,
                },
            );
        }
        LiveAuditionRequest::NoteOff {
            instrument_id,
            midi_note,
        } => {
            let target_opt = SCHEDULED_SEQUENCE.with(|c| {
                resolve_target_generator_node(&c.borrow(), instrument_id.as_deref(), false)
            });
            let mut released_any = false;
            let mut i = 0usize;
            while i < live_state.pending_note_offs.len() {
                let entry = live_state.pending_note_offs[i];
                if entry.note == midi_note && target_opt.is_none_or(|tid| tid == entry.node_id) {
                    live_state.pending_note_offs.swap_remove(i);
                    released_any = true;
                    if let Err(err) = audio_driver.send_graph_command(AudioCommand::InjectMidi(
                        entry.node_id,
                        vec![TimedMidiEvent {
                            timing: 0,
                            event: MidiEvent::NoteOff {
                                channel: entry.channel,
                                note: entry.note,
                                velocity: 0.0,
                            },
                        }],
                    )) {
                        tracing::debug!("Failed injecting live audition NoteOff: {err}");
                    }
                } else {
                    i += 1;
                }
            }
            if !released_any
                && let Some(node_id) = target_opt
                && let Err(err) = audio_driver.send_graph_command(AudioCommand::InjectMidi(
                    node_id,
                    vec![TimedMidiEvent {
                        timing: 0,
                        event: MidiEvent::NoteOff {
                            channel: 0,
                            note: midi_note,
                            velocity: 0.0,
                        },
                    }],
                ))
            {
                tracing::debug!("Failed injecting fallback live NoteOff: {err}");
            }
            if !studio_core.state().transport.is_playing {
                live_state.paused_tail_until = Some(now + PAUSED_AUDITION_RELEASE_TAIL);
            }
        }
        LiveAuditionRequest::SampleSlice {
            instrument_id,
            sample_path,
            slice_index,
            velocity,
            duration,
            preview_only,
        } => {
            let target_opt = SCHEDULED_SEQUENCE.with(|c| {
                resolve_target_generator_node(
                    &c.borrow(),
                    instrument_id.as_deref().or(sample_path.as_deref()),
                    true,
                )
            });
            let Some(node_id) = target_opt else {
                return;
            };
            let mut trigger_note = SAMPLER_SLICE_BASE_NOTE.saturating_add(slice_index);
            if preview_only {
                if let Some(ref raw_path) = sample_path
                    && let Some(resolved) =
                        resolve_project_or_runtime_sample_path(raw_path, project_root)
                    && let Some(path_str) = resolved.to_str()
                {
                    match audio_engine::io::AudioFileReader::open(path_str) {
                        Ok(reader) => {
                            let ch = usize::from(reader.channels).max(1);
                            let sr = (reader.sample_rate as f32).max(8_000.0);
                            let pcm = reader.read_samples();
                            if !pcm.is_empty() {
                                trigger_note = SAMPLER_BROWSER_PREVIEW_NOTE;
                                if let Err(err) =
                                    audio_driver.send_graph_command(AudioCommand::SendNodeMessage(
                                        node_id,
                                        GraphMessage::LoadSample {
                                            note: SAMPLER_BROWSER_PREVIEW_NOTE,
                                            data: Arc::new(pcm),
                                            sample_rate: Some(sr),
                                            channels: Some(ch),
                                            note_range: Some((
                                                SAMPLER_BROWSER_PREVIEW_NOTE,
                                                SAMPLER_BROWSER_PREVIEW_NOTE,
                                            )),
                                            velocity_range: None,
                                            base_bpm: None,
                                            layer: 0,
                                        },
                                    ))
                                {
                                    tracing::debug!("Failed loading browser preview sample: {err}");
                                }
                            }
                        }
                        Err(err) => {
                            tracing::debug!(
                                path = %path_str,
                                "Failed opening browser preview sample: {err}"
                            );
                        }
                    }
                } else {
                    trigger_note = SAMPLER_MELODIC_ROOT_NOTE;
                }
            }
            trigger_live_note_on_driver(
                studio_core,
                live_state,
                audio_driver,
                LiveNoteTriggerSpec {
                    node_id,
                    channel: 0,
                    eff_note: trigger_note,
                    velocity,
                    duration,
                    now,
                },
            );
        }
        LiveAuditionRequest::SetNodeParameter {
            node_name,
            param_name,
            value,
        } => {
            apply_live_node_parameter_to_driver(&node_name, &param_name, value, audio_driver);
        }
    }
}

/// Flushes due audition `NoteOff` events and stops the headless/hardware driver once any
/// paused-transport audition release tail has settled (`M41.4`).
pub(super) fn tick_live_audition_housekeeping(
    studio_core: &StudioCore,
    live_state: &mut NativeLiveAuditionAndMeters,
    audio_driver: &RealtimeAudioDriver,
    calibration_control: &CalibrationTestToneControl,
) {
    let now = Instant::now();
    let mut i = 0usize;
    while i < live_state.pending_note_offs.len() {
        if now >= live_state.pending_note_offs[i].release_at {
            let expired = live_state.pending_note_offs.swap_remove(i);
            if let Err(err) = audio_driver.send_graph_command(AudioCommand::InjectMidi(
                expired.node_id,
                vec![TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOff {
                        channel: expired.channel,
                        note: expired.note,
                        velocity: 0.0,
                    },
                }],
            )) {
                tracing::debug!("Failed flushing expired audition NoteOff: {err}");
            }
        } else {
            i += 1;
        }
    }

    if studio_core.state().transport.is_playing {
        live_state.paused_tail_until = None;
        return;
    }

    if let Some(until) = live_state.paused_tail_until
        && now >= until
        && live_state.pending_note_offs.is_empty()
    {
        live_state.paused_tail_until = None;
        if !calibration_control.is_enabled()
            && let Err(err) = audio_driver.stop()
        {
            tracing::debug!("Failed stopping audio driver after paused audition tail: {err}");
        }
    }
}
