//! Extended studio actions and unit/performance tests for `WasmStudioWorker` bridge events.

use alloc::{format, string::String};

use super::{ev_bool, ev_f64, ev_str, midi_pitch_to_note_name};
use crate::{bridge_commands::BridgeCommandRequest, worker::WasmStudioWorker};

impl WasmStudioWorker {
    /// Posts a lightweight `{ type: "note_off", midiNote, noteName, instrumentId }` command to the
    /// `AudioWorklet` without rebuilding the full `.vs` document or lens (`M41.4`).
    pub(crate) fn handle_lightweight_note_off(
        &mut self,
        ev: Option<&serde_json::Value>,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        let explicit_pitch = ev
            .and_then(|e| {
                e.get("pitch")
                    .or_else(|| e.get("midi_note"))
                    .or_else(|| e.get("midiNote"))
                    .and_then(serde_json::Value::as_i64)
            })
            .map(|p| p as i32)
            .or(req.pitch);
        let raw_note_name = ev
            .and_then(|e| {
                ev_str(e, "note_name")
                    .or_else(|| ev_str(e, "noteName"))
                    .or_else(|| ev_str(e, "note"))
            })
            .or(req.note_name.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let midi_note = explicit_pitch
            .map(|p| p.clamp(0, 127) as u8)
            .or_else(|| {
                raw_note_name.and_then(|n| match n.parse::<i32>() {
                    Ok(parsed) => Some(parsed.clamp(0, 127) as u8),
                    Err(_not_numeric_midi) => tonalang::theory::parse_note(n)
                        .map(|pn| pn.midi.round().clamp(0.0, 127.0) as u8),
                })
            })
            .unwrap_or(60);
        let note_name = raw_note_name.map_or_else(
            || midi_pitch_to_note_name(i32::from(midi_note)),
            String::from,
        );
        let instrument_id = ev
            .and_then(|e| {
                ev_str(e, "instrument_id")
                    .or_else(|| ev_str(e, "instrumentId"))
                    .or_else(|| ev_str(e, "track_id"))
                    .or_else(|| ev_str(e, "trackId"))
            })
            .or(req.instrument_id.as_deref())
            .or(req.track_id.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        self.post_worklet_cmd(&crate::wasm_dtos::WorkletNoteOffCmd {
            msg_type: "note_off",
            midi_note,
            note_name: &note_name,
            instrument_id,
        });
        (crate::wasm_dtos::ok_response_val(), false)
    }

    /// Posts a non-mutating `{ type: "preview_sample", sampleName, maxDurationSec }` command to
    /// the `AudioWorklet` (up to `4.0 s`) without altering live `Sampler` track params (`M41.4`).
    pub(crate) fn handle_preview_sample_worklet(
        &mut self,
        ev: Option<&serde_json::Value>,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        const MIN_PREVIEW_SEC: f64 = 0.05;
        const MAX_PREVIEW_SEC: f64 = 4.0;
        let sample_name = ev
            .and_then(|e| {
                ev_str(e, "sample_name")
                    .or_else(|| ev_str(e, "sampleName"))
                    .or_else(|| ev_str(e, "sample_path"))
                    .or_else(|| ev_str(e, "sample"))
            })
            .or(req.sample_name.as_deref())
            .or(req.sample_path.as_deref())
            .map_or("", str::trim);
        if sample_name.is_empty() {
            return (
                crate::wasm_dtos::error_response_val("preview_sample requires sample_name"),
                false,
            );
        }
        let max_duration_sec = ev
            .and_then(|e| {
                ev_f64(e, "max_duration_sec")
                    .or_else(|| ev_f64(e, "maxDurationSec"))
                    .or_else(|| ev_f64(e, "duration_seconds"))
                    .or_else(|| ev_f64(e, "durationSec"))
            })
            .or_else(|| req.duration_seconds.map(f64::from))
            .unwrap_or(MAX_PREVIEW_SEC)
            .clamp(MIN_PREVIEW_SEC, MAX_PREVIEW_SEC);
        self.post_worklet_cmd(&crate::wasm_dtos::WorkletPreviewSampleCmd {
            msg_type: "preview_sample",
            sample_name,
            max_duration_sec,
        });
        (crate::wasm_dtos::ok_response_val(), false)
    }

    /// Posts a non-mutating `{ type: "preview_instrument", slug, note, velocity, durationSec }`
    /// command to the `AudioWorklet` without colliding with spawned user tracks (`M41.10b`).
    pub(crate) fn handle_preview_instrument_worklet(
        &mut self,
        ev: Option<&serde_json::Value>,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        const MS_PER_SEC: f64 = 1000.0;
        const MIN_PREVIEW_SEC: f64 = 0.01;
        const MAX_PREVIEW_SEC: f64 = 4.0;
        let slug = ev
            .and_then(|e| {
                ev_str(e, "slug")
                    .or_else(|| ev_str(e, "archetype"))
                    .or_else(|| ev_str(e, "instrument_id"))
                    .or_else(|| ev_str(e, "waveform"))
            })
            .or(req.slug.as_deref())
            .or(req.instrument_id.as_deref())
            .or(req.voice_name.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("polysynth");
        let note_name = ev
            .and_then(|e| ev_str(e, "note").or_else(|| ev_str(e, "note_name")))
            .or(req.note.as_deref())
            .or(req.note_name.as_deref())
            .map(String::from)
            .or_else(|| {
                let pitch = ev
                    .and_then(|e| e.get("pitch").and_then(serde_json::Value::as_i64))
                    .map(|p| p as i32)
                    .or(req.pitch);
                pitch.map(midi_pitch_to_note_name)
            })
            .unwrap_or_else(|| String::from("C4"));
        let velocity = ev
            .and_then(|e| ev_f64(e, "velocity"))
            .or_else(|| req.velocity.map(f64::from))
            .unwrap_or(0.85)
            .clamp(0.05, 1.0);
        let duration_sec = ev
            .and_then(|e| {
                ev_f64(e, "durationSec")
                    .or_else(|| ev_f64(e, "duration_sec"))
                    .or_else(|| ev_f64(e, "duration_seconds"))
                    .or_else(|| {
                        ev_f64(e, "duration_ms")
                            .or_else(|| ev_f64(e, "durationMs"))
                            .map(|ms| ms / MS_PER_SEC)
                    })
            })
            .or(req.duration_sec)
            .or_else(|| req.duration_seconds.map(f64::from))
            .or_else(|| req.duration_ms.map(|ms| ms / MS_PER_SEC))
            .unwrap_or(0.5)
            .clamp(MIN_PREVIEW_SEC, MAX_PREVIEW_SEC);
        self.post_worklet_cmd(&crate::wasm_dtos::WorkletPreviewInstrumentCmd {
            msg_type: "preview_instrument",
            slug,
            note: &note_name,
            velocity,
            duration_sec,
        });
        (
            crate::wasm_dtos::to_json_val(&crate::wasm_dtos::AuditionNoteOkDto {
                status: "ok",
                note_name: &note_name,
                velocity,
            }),
            false,
        )
    }

    pub(crate) fn execute_extended_studio_action(
        &mut self,
        action: &str,
        ev: Option<&serde_json::Value>,
        req: &BridgeCommandRequest,
    ) -> Option<(serde_json::Value, bool)> {
        let code = self.core.state().code_text.clone();
        let lens = tonalang::lens::extract_document_lens(&code);
        match action {
            "render_mastered_offline_audio" | "render_offline_audio" => {
                Some(self.execute_render_offline_audio_bridge(req))
            }
            "run_co_producer_agent" | "submit_agent_prompt" => {
                Some(self.handle_wasm_agent_prompt(ev, req))
            }
            "seek_to_beat_warm" | "seek_to_beat" => Some(self.handle_wasm_seek_action(ev, req)),
            "ingest_audio_telemetry" => {
                let raw_json = req
                    .content
                    .as_deref()
                    .or(req.code.as_deref())
                    .or_else(|| ev.and_then(|e| ev_str(e, "telemetry_json")));
                let ingested = if let Some(j) = raw_json {
                    self.ingest_audio_worklet_telemetry_json(j)
                } else if let Some(e) = ev {
                    serde_json::to_string(e)
                        .is_ok_and(|j| self.ingest_audio_worklet_telemetry_json(&j))
                } else {
                    false
                };
                Some((
                    crate::wasm_dtos::to_json_val(&crate::wasm_dtos::IngestTelemetryOkDto {
                        status: "ok",
                        ingested,
                        playhead_beat: self.core.state().transport.playhead.0,
                        bpm: self.core.state().transport.bpm,
                        is_playing: self.core.state().transport.is_playing,
                    }),
                    false,
                ))
            }
            "trigger_punch_in_fx" => {
                const DEFAULT_PUNCH_IN_ACTIVE: bool = true;
                let fx = ev
                    .and_then(|e| ev_str(e, "fx").or_else(|| ev_str(e, "fx_kind")))
                    .or(req.fx_method.as_deref())
                    .or(req.new_tag.as_deref())
                    .unwrap_or("stutter_16");
                let active = ev
                    .and_then(|e| ev_bool(e, "active").or_else(|| ev_bool(e, "enabled")))
                    .unwrap_or(DEFAULT_PUNCH_IN_ACTIVE);
                let intensity = ev
                    .and_then(|e| ev_f64(e, "intensity").or_else(|| ev_f64(e, "value")))
                    .or(req.new_value)
                    .unwrap_or(0.85);
                self.core.state_mut().bump_revision();
                let (mut resp, _) = self.build_document_updated_response(true);
                self.post_worklet_cmd(&crate::wasm_dtos::WorkletPunchInFxCmd {
                    msg_type: "trigger_punch_in_fx",
                    fx_slug: fx,
                    active,
                    intensity,
                });
                if let Some(obj) = resp.as_object_mut() {
                    obj.insert(
                        String::from("fx"),
                        serde_json::Value::String(String::from(fx)),
                    );
                    obj.insert(String::from("active"), serde_json::Value::Bool(active));
                    obj.insert(
                        String::from("intensity"),
                        serde_json::Value::from(intensity),
                    );
                }
                Some((resp, true))
            }
            "jump_to_section" => {
                let sec_raw = ev
                    .and_then(|e| {
                        ev_str(e, "section_name")
                            .or_else(|| ev_str(e, "section"))
                            .or_else(|| ev_str(e, "name"))
                    })
                    .or(req.section_name.as_deref())
                    .or(req.target_id.as_deref())
                    .or(req.new_name.as_deref())
                    .unwrap_or("intro");
                let clean_sec = sec_raw.trim().trim_start_matches('#');
                let target_beat = lens
                    .sections
                    .iter()
                    .find(|s| s.name.eq_ignore_ascii_case(clean_sec))
                    .map_or(0.0, |s| s.start_beat);
                let curve = ev
                    .and_then(|e| ev_str(e, "curve"))
                    .or(req.state.as_deref())
                    .unwrap_or("s_curve");
                self.core.state_mut().transport.playhead =
                    tona_studio_protocol::ids::Beat(target_beat);
                self.core.state_mut().bump_revision();
                let (mut resp, _) = self.build_document_updated_response(true);
                self.post_worklet_cmd(&crate::wasm_dtos::WorkletSectionNavCmd {
                    msg_type: "jump_to_section",
                    section_name: clean_sec,
                    target_beat,
                    pre_roll_beats: 0.25,
                    morph_bars: 0.0,
                    curve,
                });
                if let Some(obj) = resp.as_object_mut() {
                    obj.insert(
                        String::from("section_name"),
                        serde_json::Value::String(String::from(clean_sec)),
                    );
                    obj.insert(
                        String::from("target_beat"),
                        serde_json::Value::from(target_beat),
                    );
                }
                Some((resp, true))
            }
            "morph_to_section" => {
                let sec_raw = ev
                    .and_then(|e| {
                        ev_str(e, "section_name")
                            .or_else(|| ev_str(e, "section"))
                            .or_else(|| ev_str(e, "name"))
                    })
                    .or(req.section_name.as_deref())
                    .or(req.target_id.as_deref())
                    .or(req.new_name.as_deref())
                    .unwrap_or("intro");
                let clean_sec = sec_raw.trim().trim_start_matches('#');
                let target_beat = lens
                    .sections
                    .iter()
                    .find(|s| s.name.eq_ignore_ascii_case(clean_sec))
                    .map_or(0.0, |s| s.start_beat);
                let morph_bars = ev
                    .and_then(|e| ev_f64(e, "morph_bars").or_else(|| ev_f64(e, "bars")))
                    .or(req.new_duration_beats)
                    .unwrap_or(4.0)
                    .clamp(0.25, 32.0);
                let curve = ev
                    .and_then(|e| ev_str(e, "curve"))
                    .or(req.state.as_deref())
                    .unwrap_or("s_curve");
                // Smooth morph MUST NOT snap `transport.playhead` like a plain seek!
                self.core.state_mut().bump_revision();
                let (mut resp, _) = self.build_document_updated_response(true);
                self.post_worklet_cmd(&crate::wasm_dtos::WorkletSectionNavCmd {
                    msg_type: "morph_to_section",
                    section_name: clean_sec,
                    target_beat,
                    pre_roll_beats: 0.25,
                    morph_bars,
                    curve,
                });
                if let Some(obj) = resp.as_object_mut() {
                    obj.insert(
                        String::from("section_name"),
                        serde_json::Value::String(String::from(clean_sec)),
                    );
                    obj.insert(
                        String::from("target_beat"),
                        serde_json::Value::from(target_beat),
                    );
                    obj.insert(
                        String::from("morph_bars"),
                        serde_json::Value::from(morph_bars),
                    );
                    obj.insert(
                        String::from("curve"),
                        serde_json::Value::String(String::from(curve)),
                    );
                }
                Some((resp, true))
            }
            "set_calibration_test_tone" | "play_test_tone" => {
                const DEFAULT_TEST_TONE_ENABLED: bool = true;
                let enabled = ev
                    .and_then(|e| ev_bool(e, "enabled").or_else(|| ev_bool(e, "active")))
                    .unwrap_or(DEFAULT_TEST_TONE_ENABLED);
                let freq_hz = ev
                    .and_then(|e| ev_f64(e, "frequency_hz").or_else(|| ev_f64(e, "freq_hz")))
                    .or(req.new_value)
                    .unwrap_or(440.0);
                let level_db = ev
                    .and_then(|e| ev_f64(e, "level_db").or_else(|| ev_f64(e, "gain_db")))
                    .unwrap_or(-12.0);
                self.core.state_mut().bump_revision();
                self.post_worklet_cmd(&crate::wasm_dtos::WorkletCalibrationToneCmd {
                    msg_type: "set_calibration_test_tone",
                    enabled,
                    frequency_hz: freq_hz,
                    level_db,
                });
                let transport_state = if self.core.state().transport.is_playing {
                    "playing"
                } else {
                    "paused"
                };
                Some((
                    crate::wasm_dtos::to_json_val(&crate::wasm_dtos::CalibrationRouteStatusDto {
                        status: "audio_route_status",
                        calibration_test_tone_enabled: enabled,
                        frequency_hz: freq_hz,
                        level_db,
                        active_output_device: "WebAudio Default Output",
                        effective_input_device: "WebAudio Default Input",
                        is_bluetooth_a2dp_output: false,
                        transport_state,
                        sample_rate: 48_000,
                        buffer_frames: 128,
                        hardware_channels: 2,
                    }),
                    true,
                ))
            }
            "preview_instrument" => Some(self.handle_preview_instrument_worklet(ev, req)),
            "audition_note" | "play_note" => {
                const MS_PER_SEC: f64 = 1000.0;
                const MIN_AUDITION_SEC: f64 = 0.01;
                let note_name = ev
                    .and_then(|e| ev_str(e, "note_name").or_else(|| ev_str(e, "note")))
                    .or(req.note_name.as_deref())
                    .map(String::from)
                    .or_else(|| {
                        let pitch = ev
                            .and_then(|e| e.get("pitch").and_then(serde_json::Value::as_i64))
                            .map(|p| p as i32)
                            .or(req.pitch);
                        pitch.map(midi_pitch_to_note_name)
                    })
                    .unwrap_or_else(|| String::from("C4"));
                let duration_sec = ev
                    .and_then(|e| {
                        ev_f64(e, "duration_sec")
                            .or_else(|| ev_f64(e, "durationSec"))
                            .or_else(|| {
                                ev_f64(e, "duration_ms")
                                    .or_else(|| ev_f64(e, "durationMs"))
                                    .map(|ms| (ms / MS_PER_SEC).max(MIN_AUDITION_SEC))
                            })
                            .or_else(|| ev_f64(e, "duration"))
                    })
                    .or_else(|| req.duration_seconds.map(f64::from))
                    .or_else(|| {
                        req.duration_ms
                            .map(|ms| (ms / MS_PER_SEC).max(MIN_AUDITION_SEC))
                    })
                    .unwrap_or(0.35);
                let waveform = ev
                    .and_then(|e| {
                        ev_str(e, "instrument_id")
                            .or_else(|| ev_str(e, "track_id"))
                            .or_else(|| ev_str(e, "waveform"))
                    })
                    .or(req.instrument_id.as_deref())
                    .or(req.track_id.as_deref())
                    .unwrap_or("sawtooth");
                let velocity = ev
                    .and_then(|e| ev_f64(e, "velocity"))
                    .or_else(|| req.velocity.map(f64::from))
                    .unwrap_or(0.85);
                self.post_worklet_cmd(&crate::wasm_dtos::WorkletPlayNoteCmd {
                    msg_type: "play_note",
                    note_name: &note_name,
                    duration_sec,
                    waveform,
                    velocity,
                });
                Some((
                    crate::wasm_dtos::to_json_val(&crate::wasm_dtos::AuditionNoteOkDto {
                        status: "ok",
                        note_name: &note_name,
                        velocity,
                    }),
                    false,
                ))
            }
            "audition_drum" | "play_drum" => {
                let drum_type = ev
                    .and_then(|e| {
                        ev_str(e, "drum_type")
                            .or_else(|| ev_str(e, "voice_name"))
                            .or_else(|| ev_str(e, "instrument_id"))
                    })
                    .or(req.voice_name.as_deref())
                    .or(req.instrument_id.as_deref())
                    .unwrap_or("perc");
                let velocity = ev
                    .and_then(|e| ev_f64(e, "velocity"))
                    .or_else(|| req.velocity.map(f64::from))
                    .unwrap_or(0.85);
                self.post_worklet_cmd(&crate::wasm_dtos::WorkletPlayDrumCmd {
                    msg_type: "play_drum",
                    drum_type,
                    velocity,
                });
                Some((
                    crate::wasm_dtos::to_json_val(&crate::wasm_dtos::AuditionDrumOkDto {
                        status: "ok",
                        drum_type,
                        velocity,
                    }),
                    false,
                ))
            }
            "note_off" => Some(self.handle_lightweight_note_off(ev, req)),
            "preview_sample" => Some(self.handle_preview_sample_worklet(ev, req)),
            "start_take_recording" | "stop_take_recording" => {
                let track_id = ev
                    .and_then(|e| ev_str(e, "track_id"))
                    .or(req.track_id.as_deref())
                    .unwrap_or("");
                let beat = ev
                    .and_then(|e| {
                        ev_f64(e, "start_beat")
                            .or_else(|| ev_f64(e, "end_beat"))
                            .or_else(|| ev_f64(e, "beat"))
                    })
                    .or(req.start_beat)
                    .or(req.end_beat)
                    .unwrap_or_else(|| self.core.state().transport.playhead.0);
                if action == "start_take_recording" {
                    self.post_worklet_cmd(&crate::wasm_dtos::WorkletStartTakeRecCmd {
                        msg_type: "start_take_recording",
                        track_id,
                        start_beat: beat,
                    });
                } else {
                    self.post_worklet_cmd(&crate::wasm_dtos::WorkletStopTakeRecCmd {
                        msg_type: "stop_take_recording",
                        track_id,
                        end_beat: beat,
                    });
                }
                Some((
                    crate::wasm_dtos::to_json_val(&crate::wasm_dtos::OkActionDto {
                        status: "ok",
                        action,
                    }),
                    false,
                ))
            }
            "add_comment_pin" => {
                let pin_id = ev
                    .and_then(|e| ev_str(e, "pin_id").or_else(|| ev_str(e, "id")))
                    .or(req.target_id.as_deref())
                    .unwrap_or("pin_1");
                let bar = ev
                    .and_then(|e| ev_f64(e, "bar_position").or_else(|| ev_f64(e, "bar")))
                    .or_else(|| req.start_beat.map(|b| (b / 4.0) + 1.0))
                    .unwrap_or(1.0);
                let summary = ev
                    .and_then(|e| {
                        ev_str(e, "summary")
                            .or_else(|| ev_str(e, "text"))
                            .or_else(|| ev_str(e, "body"))
                    })
                    .or(req.prompt.as_deref())
                    .or(req.content.as_deref())
                    .unwrap_or("Comment");
                let beat = ((bar - 1.0).max(0.0)) * 4.0;
                let mid = self.core.state_mut().next_marker_id();
                self.core
                    .state_mut()
                    .markers
                    .push(tona_studio_core::MarkerState::new(
                        mid,
                        tona_studio_protocol::ids::Beat(beat),
                        format!("{pin_id}: {summary}"),
                    ));
                self.core.state_mut().bump_revision();
                let (mut resp, _) = self.build_document_updated_response(true);
                if let Some(obj) = resp.as_object_mut() {
                    obj.insert(
                        String::from("pin_id"),
                        serde_json::Value::String(String::from(pin_id)),
                    );
                    obj.insert(String::from("bar_position"), serde_json::Value::from(bar));
                    obj.insert(
                        String::from("summary"),
                        serde_json::Value::String(String::from(summary)),
                    );
                }
                Some((resp, true))
            }
            "set_comment_pin_resolved" | "reply_comment_pin" => {
                let pin_id = ev
                    .and_then(|e| ev_str(e, "pin_id").or_else(|| ev_str(e, "id")))
                    .or(req.target_id.as_deref())
                    .unwrap_or("pin_1");
                let resolved = ev
                    .and_then(|e| ev_bool(e, "resolved"))
                    .unwrap_or(action == "set_comment_pin_resolved");
                if resolved {
                    self.core
                        .state_mut()
                        .markers
                        .retain(|m| !m.label.starts_with(&format!("{pin_id}:")));
                }
                self.core.state_mut().bump_revision();
                let (mut resp, _) = self.build_document_updated_response(true);
                if let Some(obj) = resp.as_object_mut() {
                    obj.insert(
                        String::from("pin_id"),
                        serde_json::Value::String(String::from(pin_id)),
                    );
                    obj.insert(String::from("resolved"), serde_json::Value::Bool(resolved));
                }
                Some((resp, true))
            }
            "save_preferences" | "update_preferences" | "configure_audio_device" => {
                if let Some(e) = ev {
                    if let Some(theme) = ev_str(e, "theme") {
                        self.core.state_mut().theme = String::from(theme);
                    }
                    if let Some(q) =
                        ev_str(e, "default_quantize_grid").or_else(|| ev_str(e, "quantize_grid"))
                    {
                        self.core
                            .state_mut()
                            .preferences
                            .project
                            .default_quantize_grid =
                            tona_studio_core::intents::devices::normalize_quantize_grid(q);
                    }
                    match serde_json::to_string(e) {
                        Ok(json_str) => {
                            self.apply_metronome_preferences_from_json(&json_str);
                            self.core.state_mut().preferences_json = json_str;
                        }
                        Err(err) => {
                            tracing::warn!("set_preferences serialization warning: {err}");
                        }
                    }
                } else if let Some(ref content) = req.content {
                    let cloned = content.clone();
                    self.apply_metronome_preferences_from_json(&cloned);
                    self.core.state_mut().preferences_json = cloned;
                }
                self.core.state_mut().bump_revision();
                self.core.state_mut().slice_versions.bump_preferences();
                Some(self.build_document_updated_response(true))
            }
            "set_node_parameter" => {
                let node_name = ev
                    .and_then(|e| ev_str(e, "node_name").or_else(|| ev_str(e, "nodeName")))
                    .or(req.instrument_id.as_deref())
                    .or(req.track_id.as_deref())
                    .or(req.target_id.as_deref())
                    .unwrap_or("master");
                let param_name = ev
                    .and_then(|e| ev_str(e, "param_name").or_else(|| ev_str(e, "paramName")))
                    .or(req.var_name.as_deref())
                    .or(req.new_name.as_deref())
                    .unwrap_or("cutoff");
                let value = ev
                    .and_then(|e| ev_f64(e, "value"))
                    .or(req.new_value)
                    .unwrap_or(0.0);
                self.post_worklet_cmd(&crate::wasm_dtos::WorkletSetNodeParamCmd {
                    msg_type: "set_node_parameter",
                    node_name,
                    param_name,
                    value,
                });
                Some((crate::wasm_dtos::ok_response_val(), false))
            }
            "get_audio_route_status"
            | "set_video_subsystem_enabled"
            | "set_spatial_head_tracking" => {
                let transport_state = if self.core.state().transport.is_playing {
                    "playing"
                } else {
                    "stopped"
                };
                Some((
                    crate::wasm_dtos::to_json_val(&crate::wasm_dtos::AudioRouteStatusDto {
                        status: "audio_route_status",
                        active_output_device: "WebAudio AudioWorklet",
                        effective_input_device: "WebAudio MediaStream",
                        is_bluetooth_a2dp_output: false,
                        transport_state,
                        sample_rate: 48_000,
                        buffer_frames: 128,
                        hardware_channels: 2,
                        status_banner: None,
                        video_subsystem_enabled: true,
                        video_dispatch_count: self.video_frame_counter,
                    }),
                    false,
                ))
            }
            "step_audio_and_capture_telemetry" => {
                let playing = self.core.state().transport.is_playing;
                let beat = self.core.state().transport.playhead.0;
                let bpm = self.core.state().transport.bpm;
                Some((
                    crate::wasm_dtos::to_json_val(&crate::wasm_dtos::TelemetryStatusDto {
                        status: "telemetry",
                        current_beat: beat,
                        playhead_beat: beat,
                        bpm,
                        is_running: playing,
                        is_playing: playing,
                    }),
                    false,
                ))
            }
            "render_video_stage_frame" => Some(self.execute_render_video_stage_frame(req)),
            "export_video" => Some(self.execute_export_video(req)),
            other => self.execute_jj_vcs_action(other, ev, req),
        }
    }

    /// Applies a `seek_to_beat` / `seek_to_beat_warm` command to the worker's `StudioCore`
    /// transport and (unless `forward_to_audio_worklet == false`) forwards it to the
    /// `AudioWorklet`.
    ///
    /// A seek without an explicit beat is rejected instead of silently seeking to beat `0.0`,
    /// which previously raced the main thread's correct worklet seek and restarted playback
    /// from the song start.
    fn handle_wasm_seek_action(
        &mut self,
        ev: Option<&serde_json::Value>,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        const DEFAULT_PRE_ROLL_BEATS: f64 = 0.25;
        const MAX_PRE_ROLL_BEATS: f64 = 4.0;
        let explicit_beat = ev
            .and_then(|e| {
                ev_f64(e, "target_beat")
                    .or_else(|| ev_f64(e, "beat"))
                    .or_else(|| ev_f64(e, "playhead_beat"))
            })
            .or(req.target_beat)
            .or(req.beat)
            .or(req.start_beat)
            .or(req.new_value)
            .filter(|b| b.is_finite());
        let Some(raw_beat) = explicit_beat else {
            return (
                crate::wasm_dtos::to_json_val(&crate::wasm_dtos::ErrorStatusDto {
                    status: "error",
                    message: String::from(
                        "seek_to_beat requires an explicit target_beat (or beat) value",
                    ),
                }),
                false,
            );
        };
        let target_beat = raw_beat.max(0.0);
        let pre_roll_beats = ev
            .and_then(|e| ev_f64(e, "pre_roll_beats").or_else(|| ev_f64(e, "preRollBeats")))
            .unwrap_or(DEFAULT_PRE_ROLL_BEATS)
            .clamp(0.0, MAX_PRE_ROLL_BEATS);
        let requested_playing = ev.and_then(|e| ev_bool(e, "is_playing")).or(req.is_playing);
        if let Some(playing) = requested_playing {
            self.core.state_mut().transport.is_playing = playing;
        }
        self.core.state_mut().transport.playhead = tona_studio_protocol::ids::Beat(target_beat);
        self.core.state_mut().bump_revision();
        self.core.state_mut().slice_versions.bump_transport();
        let forward_to_worklet = ev
            .and_then(|e| ev_bool(e, "forward_to_audio_worklet"))
            .or(req.forward_to_audio_worklet)
            != Some(false);
        if forward_to_worklet {
            self.post_worklet_cmd(&crate::wasm_dtos::WorkletSeekWarmCmd {
                msg_type: "seek_to_beat_warm",
                target_beat,
                pre_roll_beats,
            });
        }
        let playing = self.core.state().transport.is_playing;
        (
            crate::wasm_dtos::to_json_val(&crate::wasm_dtos::TelemetryStatusDto {
                status: "telemetry",
                playhead_beat: target_beat,
                current_beat: target_beat,
                bpm: self.core.state().transport.bpm,
                is_playing: playing,
                is_running: playing,
            }),
            true,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEEK_TEST_SESSION: &str = "#s=seek_session";

    #[test]
    fn test_flat_seek_command_uses_explicit_beat_and_never_defaults_to_zero() {
        let mut worker = WasmStudioWorker::new();
        worker.drain_audio_worklet_messages();

        let flat_seek =
            r#"{"cmd":"seek_to_beat_warm","beat":16.25,"target_beat":16.25,"is_playing":true}"#;
        let resp = worker.execute_bridge_command_json(flat_seek, SEEK_TEST_SESSION);
        assert!(resp.contains("\"playhead_beat\":16.25"), "{resp}");
        assert!((worker.core.state().transport.playhead.0 - 16.25).abs() < 1e-9);
        assert!(worker.core.state().transport.is_playing);
        let outbox = worker.drain_audio_worklet_messages().join("\n");
        assert!(outbox.contains("\"targetBeat\":16.25"), "{outbox}");
        assert!(!outbox.contains("\"targetBeat\":0.0"), "{outbox}");

        let missing_beat = r#"{"cmd":"seek_to_beat_warm","is_playing":false}"#;
        let err = worker.execute_bridge_command_json(missing_beat, SEEK_TEST_SESSION);
        assert!(err.contains("\"status\":\"error\""), "{err}");
        assert!((worker.core.state().transport.playhead.0 - 16.25).abs() < 1e-9);
        assert_eq!(
            worker.drain_audio_worklet_messages(),
            alloc::vec::Vec::<String>::new()
        );
    }

    #[test]
    fn test_main_thread_transport_sync_does_not_forward_seek_to_audio_worklet() {
        let mut worker = WasmStudioWorker::new();
        worker.drain_audio_worklet_messages();
        let sync_only = r#"{"cmd":"seek_to_beat_warm","beat":8.0,"is_playing":false,"forward_to_audio_worklet":false}"#;
        let resp = worker.execute_bridge_command_json(sync_only, SEEK_TEST_SESSION);
        assert!(resp.contains("\"playhead_beat\":8.0"), "{resp}");
        assert!((worker.core.state().transport.playhead.0 - 8.0).abs() < 1e-9);
        assert!(!worker.core.state().transport.is_playing);
        assert_eq!(
            worker.drain_audio_worklet_messages(),
            alloc::vec::Vec::<String>::new(),
            "main-thread transport sync must not race the worklet with a second seek"
        );
    }
    #[test]
    fn test_concrete_monolith_50_iterations_worker_bridge_command_throughput() {
        let preset = tonalang::presets::get_presets()
            .into_iter()
            .find(|p| p.id == "concrete_monolith")
            .expect("concrete_monolith preset should exist");
        let mut worker = WasmStudioWorker::new();
        worker.apply_mutated_code_verbatim(preset.code);
        let start = std::time::Instant::now();
        for i in 0..50 {
            let bpm = 128.0 + f64::from(i % 10);
            let req = alloc::format!(
                "{{\"cmd\":\"dispatch_studio_event\",\"event\":{{\"event_kind\":\"set_bpm\",\"bpm\":{bpm}}}}}"
            );
            let resp = worker.execute_bridge_command_json(&req, "bench_proj");
            assert!(resp.contains("document_updated"));
        }
        let elapsed = start.elapsed();
        std::eprintln!(
            "[bench] 50x execute_bridge_command_json(concrete_monolith): {:?} ({:.2} ms/iter)",
            elapsed,
            elapsed.as_secs_f64() * 1000.0 / 50.0
        );
        let mutated_snapshot = worker.core.state().code_text.clone();
        assert_ne!(mutated_snapshot, "");
        assert!(worker.core.undo().is_some());
        assert_ne!(worker.core.state().code_text, "");
        assert!(worker.core.redo().is_some());
        assert_eq!(worker.core.state().code_text, mutated_snapshot);
    }

    #[test]
    fn test_set_track_mix_preserves_volume_and_handles_sends_and_extended_events() {
        let mut worker = WasmStudioWorker::new();
        let init_code = r#"bpm: 128
lead = PolySynth(waveform: #saw)
mix {
    lead -4.5db
    master 0.0db
}
#intro 4bars {
    lead [C4 _ Eb4 _]
}
"#;
        assert!(
            tonalang::compile(init_code).diagnostics.is_empty(),
            "init_code fixture must compile cleanly under single-dialect rules"
        );
        let (_, loaded) = worker.execute_bridge_command(
            &BridgeCommandRequest {
                cmd: String::from("load_script"),
                code: Some(String::from(init_code)),
                ..BridgeCommandRequest::default()
            },
            "test_proj",
        );
        assert!(loaded);

        let (resp, mutated) = worker.execute_bridge_command(
            &BridgeCommandRequest {
                cmd: String::from("dispatch_studio_event"),
                event: Some(serde_json::json!({
                    "event_kind": "set_track_mix",
                    "track_id": "lead",
                    "send_a_db": -12.0,
                    "send_b_db": -18.0,
                    "output_bus": "Master",
                })),
                ..BridgeCommandRequest::default()
            },
            "test_proj",
        );
        assert!(mutated);
        let code = resp["code"].as_str().unwrap();
        assert!(
            code.contains("-4.5db") && !code.contains("-4.5.db"),
            "volume must not be clobbered to 0db or dot-qualified: {code}"
        );
        assert!(
            code.contains("send_1: -12db") && !code.contains("-12.0.db"),
            "send_a_db must map to canonical send_1: -12db: {code}"
        );
        assert!(
            code.contains("send_2: -18db") && !code.contains("-18.0.db"),
            "send_b_db must map to canonical send_2: -18db: {code}"
        );

        let (agent_resp, agent_mutated) = worker.execute_bridge_command(
            &BridgeCommandRequest {
                cmd: String::from("submit_agent_prompt"),
                prompt: Some(String::from("make it darker")),
                ..BridgeCommandRequest::default()
            },
            "test_proj",
        );
        assert!(!agent_mutated);
        assert_eq!(agent_resp["status"], "error");
        assert_eq!(agent_resp["is_error"], true);
        assert_eq!(
            agent_resp["error"],
            "LLM endpoint unreachable in offline WASM worker"
        );

        for kind in [
            "trigger_punch_in_fx",
            "jump_to_section",
            "morph_to_section",
            "set_calibration_test_tone",
            "add_comment_pin",
            "set_comment_pin_resolved",
            "save_preferences",
            "jj_create_named_snapshot",
            "jj_fork_project",
        ] {
            let (r, m) = worker.execute_bridge_command(
                &BridgeCommandRequest {
                    cmd: String::from("dispatch_studio_event"),
                    event: Some(serde_json::json!({ "event_kind": kind, "section_name": "intro" })),
                    ..BridgeCommandRequest::default()
                },
                "test_proj",
            );
            assert!(m, "{kind} must update StudioCore state");
            assert_ne!(r["status"], "error", "{kind} must succeed");
        }

        let (_, loaded_def) = worker.execute_bridge_command(
            &BridgeCommandRequest {
                cmd: String::from("load_script"),
                code: Some(String::from(tonalang::DEFAULT_INITIAL_SCRIPT)),
                ..BridgeCommandRequest::default()
            },
            "test_proj",
        );
        assert!(loaded_def);
        let initial_inst_count =
            tonalang::lens::extract_document_lens(tonalang::DEFAULT_INITIAL_SCRIPT)
                .instruments
                .len();
        for (vname, mtype) in [
            ("tine_piano", "TinePiano"),
            ("wavetable_synth", "Wavetable"),
            ("tonarack_clap", "TonaRack CLAP"),
            ("tonarack_vst3", "TonaRack VST3"),
        ] {
            let (sp_resp, sp_mutated) = worker.execute_bridge_command(
                &BridgeCommandRequest {
                    cmd: String::from("spawn_instrument"),
                    var_name: Some(String::from(vname)),
                    module_type: Some(String::from(mtype)),
                    ..BridgeCommandRequest::default()
                },
                "test_proj",
            );
            assert!(sp_mutated);
            assert_eq!(sp_resp["status"], "document_updated");
        }
        let final_code = worker.core.state().code_text.clone();
        let final_lens = tonalang::lens::extract_document_lens(&final_code);
        assert_eq!(
            final_lens.instruments.len(),
            initial_inst_count + 4,
            "Expected {} instruments including tonarack_clap and tonarack_vst3, got: {:?}",
            initial_inst_count + 4,
            final_lens
                .instruments
                .iter()
                .map(|i| &i.instrument_id)
                .collect::<Vec<_>>()
        );
        assert!(!final_code.contains("tonarack_clap [x"));
        assert!(!final_code.contains("tonarack_vst3 [x"));
        let unexpected_diags: Vec<_> = final_lens
            .diagnostics
            .iter()
            .filter(|d| !(d.severity == "warning" && d.message.starts_with("W011:")))
            .collect();
        assert_eq!(
            unexpected_diags.len(),
            0,
            "Expected zero compile errors/non-W011 warnings on spawned-instrument script, got: {unexpected_diags:?}"
        );

        let _prior_cmds = worker.drain_audio_worklet_messages();
        let (prev_resp, prev_mutated) = worker.execute_bridge_command(
            &BridgeCommandRequest {
                cmd: String::from("preview_instrument"),
                slug: Some(String::from("polysynth")),
                note: Some(String::from("E3")),
                velocity: Some(0.82),
                duration_sec: Some(0.45),
                ..BridgeCommandRequest::default()
            },
            "test_proj",
        );
        assert!(
            !prev_mutated,
            "preview_instrument must never mutate StudioCore"
        );
        assert_eq!(prev_resp["status"], "ok");
        let worklet_cmds = worker.drain_audio_worklet_messages();
        assert_eq!(worklet_cmds.len(), 1);
        let parsed_cmd: serde_json::Value =
            serde_json::from_str(&worklet_cmds[0]).expect("worklet cmd json");
        assert_eq!(parsed_cmd["type"], "preview_instrument");
        assert_eq!(parsed_cmd["slug"], "polysynth");
        assert_eq!(parsed_cmd["note"], "E3");

        let (rack_resp, rack_mut) = worker.execute_bridge_command(
            &BridgeCommandRequest {
                cmd: String::from("spawn_instrument"),
                var_name: Some(String::from("snare")),
                module_type: Some(String::from("DrumRack")),
                ..BridgeCommandRequest::default()
            },
            "test_proj",
        );
        assert!(rack_mut);
        assert!(
            rack_resp["code"].as_str().is_some_and(
                |c| c.contains("snare_2 = DrumRack()") || c.contains("snare = DrumRack()")
            ),
            "DrumRack must always spawn DrumRack() even when var_name is 'snare': {rack_resp}"
        );
    }
}
