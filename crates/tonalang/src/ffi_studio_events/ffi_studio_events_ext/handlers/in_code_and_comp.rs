use crate::{
    ffi::{StudioBridgeResponse, StudioInnerState},
    ffi_studio_events::take_recording::{CompTakeSegmentSpec, comp_takes_into_song},
    ffi_studio_state::{
        AudioStemPlacementInput, CompTakeSegmentInput,
        apply_new_source_with_compile_result_and_persist,
    },
    ffi_workspace_ext::resolve_script_track_ident,
    lens::{
        InCodeTokenKind, SurgicalEditResult, apply_tag_selection, apply_value_scrub,
        extract_document_lens,
        workspace::{
            AudioStemPlacement, SongClipMutation, apply_song_clip_mutation_to_source,
            place_audio_clip_on_timeline_in_source, place_multi_stem_audio_clips_in_source,
        },
    },
};

fn format_validate_and_persist_audio_mutation(
    state: &mut StudioInnerState,
    updated_source: &str,
    extra_sample_keys: &[String],
    description: &str,
) -> StudioBridgeResponse {
    let formatted = crate::formatter::format_script(updated_source);
    let mut sample_keys: Vec<String> = state.runtime.sample_bank.keys().cloned().collect();
    for key in extra_sample_keys {
        if !key.trim().is_empty() && !sample_keys.iter().any(|existing| existing == key) {
            sample_keys.push(key.clone());
        }
    }
    let compile_res =
        match crate::ffi_workspace_ext::validate_ui_intent_candidate_source_with_samples(
            &formatted,
            Some(&state.storage_dir),
            &sample_keys,
        ) {
            Ok(res) => res,
            Err(message) => return StudioBridgeResponse::Error { message },
        };
    apply_new_source_with_compile_result_and_persist(
        state,
        formatted,
        compile_res,
        true,
        description,
    )
}

/// Dispatches native FFI `StudioDomainEvent::PlaceAudioClipOnTimeline` via Rust SSOT (`M39.3`).
pub fn handle_place_audio_clip_on_timeline(
    state: &mut StudioInnerState,
    stem: &AudioStemPlacementInput,
    start_beat: f64,
) -> StudioBridgeResponse {
    let (updated, track_id) = match place_audio_clip_on_timeline_in_source(
        &state.source,
        stem.target_track.as_deref(),
        start_beat,
        &stem.sample_path,
        stem.duration_beats,
        stem.clip_bpm,
    ) {
        Ok(res) => res,
        Err(message) => return StudioBridgeResponse::Error { message },
    };
    let desc = format!("Place audio clip {} on {track_id}", stem.sample_path.trim());
    format_validate_and_persist_audio_mutation(
        state,
        &updated,
        std::slice::from_ref(&stem.sample_path),
        &desc,
    )
}

/// Dispatches native FFI `StudioDomainEvent::PlaceMultiStemAudioClips` via Rust SSOT (`M39.3`).
pub fn handle_place_multi_stem_audio_clips(
    state: &mut StudioInnerState,
    stems: &[AudioStemPlacementInput],
    start_beat: f64,
) -> StudioBridgeResponse {
    let specs: Vec<AudioStemPlacement> = stems
        .iter()
        .map(|s| AudioStemPlacement {
            sample_path: s.sample_path.clone(),
            dur_beats: s.duration_beats,
            clip_bpm: s.clip_bpm,
            target_track: s.target_track.clone(),
        })
        .collect();
    let (updated, track_ids) =
        match place_multi_stem_audio_clips_in_source(&state.source, &specs, start_beat) {
            Ok(res) => res,
            Err(message) => return StudioBridgeResponse::Error { message },
        };
    let extra_keys: Vec<String> = stems.iter().map(|s| s.sample_path.clone()).collect();
    let desc = format!("Place {} audio stems onto timeline", track_ids.len());
    format_validate_and_persist_audio_mutation(state, &updated, &extra_keys, &desc)
}

/// Dispatches native FFI `StudioDomainEvent::UpdateAudioClipProperties` via Rust SSOT (`M39.3`).
pub fn handle_update_audio_clip_properties(
    state: &mut StudioInnerState,
    track_id: &str,
    clip_id: &str,
    mutation: &SongClipMutation,
) -> StudioBridgeResponse {
    let ident = resolve_script_track_ident(track_id, &state.lens);
    let target = if track_id.trim().is_empty() {
        ident.as_str()
    } else {
        track_id.trim()
    };
    let (updated, desc) = match apply_song_clip_mutation_to_source(
        &state.source,
        target,
        clip_id,
        mutation,
        &state.lens,
    ) {
        Ok(res) => res,
        Err(message) => return StudioBridgeResponse::Error { message },
    };
    format_validate_and_persist_audio_mutation(state, &updated, &[], &desc)
}

/// Dispatches native FFI `StudioDomainEvent::RenderCompTakes` into
/// [`comp_takes_into_song`] and persists the resulting `song { }` update (`M39.4`).
pub fn handle_render_comp_takes(
    state: &mut StudioInnerState,
    track_id: &str,
    crossfade_ms: f32,
    segments: &[CompTakeSegmentInput],
) -> StudioBridgeResponse {
    let ident = resolve_script_track_ident(track_id, &state.lens);
    let specs: Vec<CompTakeSegmentSpec> = segments
        .iter()
        .map(|seg| {
            let trimmed_path = seg.take_path.trim();
            let resolved_path = if !trimmed_path.is_empty() {
                String::from(trimmed_path)
            } else if let Some(tid) = seg
                .take_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                if std::path::Path::new(tid)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"))
                {
                    String::from(tid)
                } else {
                    format!("audio/rec/{ident}_{tid}.wav")
                }
            } else {
                String::new()
            };
            CompTakeSegmentSpec {
                take_path: resolved_path,
                start_beat: seg.start_beat,
                end_beat: seg.end_beat,
                source_offset_beats: seg.source_offset_beats,
            }
        })
        .collect();

    let outcome = match comp_takes_into_song(state, track_id, &specs, crossfade_ms) {
        Ok(out) => out,
        Err(message) => return StudioBridgeResponse::Error { message },
    };
    let formatted = crate::formatter::format_script(&outcome.updated_source);
    let sample_keys: Vec<String> = state.runtime.sample_bank.keys().cloned().collect();
    let compile_res =
        match crate::ffi_workspace_ext::validate_ui_intent_candidate_source_with_samples(
            &formatted,
            Some(&state.storage_dir),
            &sample_keys,
        ) {
            Ok(res) => res,
            Err(message) => return StudioBridgeResponse::Error { message },
        };
    let desc = format!(
        "Render multi-take comp {} ({} frames, {:.1}ms xfade)",
        outcome.comp_path,
        outcome.total_frames,
        crossfade_ms.max(0.0)
    );
    apply_new_source_with_compile_result_and_persist(state, formatted, compile_res, true, &desc)
}

/// Coordinate and value payload for [`resolve_and_scrub_in_code_value`].
#[derive(Debug, Clone, Copy, Default)]
pub struct InCodeScrubParams<'a> {
    pub start_byte: Option<usize>,
    pub end_byte: Option<usize>,
    pub new_value: Option<f64>,
    pub unit: Option<&'a str>,
    pub line: Option<usize>,
    pub col: Option<usize>,
    pub delta: Option<f64>,
}

pub fn resolve_and_scrub_in_code_value(
    source: &str,
    params: &InCodeScrubParams<'_>,
) -> Result<SurgicalEditResult, String> {
    let InCodeScrubParams {
        start_byte,
        end_byte,
        new_value,
        unit,
        line,
        col,
        delta,
    } = *params;
    if let (Some(s), Some(e), Some(nv)) = (start_byte, end_byte, new_value)
        && e > s
    {
        return apply_value_scrub(source, s, e, nv, unit);
    }

    let lens = extract_document_lens(source);
    let numeric_vals: Vec<_> = lens
        .in_code_values
        .iter()
        .filter(|v| v.kind == InCodeTokenKind::NumberUnit || v.numeric_value.is_some())
        .collect();

    let target = if let (Some(s), Some(e)) = (start_byte, end_byte)
        && e > s
    {
        numeric_vals
            .iter()
            .find(|v| v.span.start_byte == s || (v.span.start_byte <= s && v.span.end_byte >= e))
            .copied()
    } else if let Some(l) = line {
        let on_line = |target_line: usize| {
            numeric_vals
                .iter()
                .filter(|v| v.span.line == target_line)
                .min_by_key(|v| col.map_or(0, |c| v.span.column.abs_diff(c.max(1))))
                .copied()
        };
        on_line(l).or_else(|| on_line(l.saturating_add(1)))
    } else {
        None
    }
    .or_else(|| numeric_vals.first().copied())
    .ok_or_else(|| String::from("No scrubbable numeric value found in script"))?;

    let old_val = target.numeric_value.unwrap_or(target.default_value);
    let resolved_new_value = new_value.unwrap_or_else(|| old_val + delta.unwrap_or(0.0));
    let resolved_unit = unit.or(target.unit.as_deref());
    apply_value_scrub(
        source,
        target.span.start_byte,
        target.span.end_byte,
        resolved_new_value,
        resolved_unit,
    )
}

pub fn resolve_and_select_in_code_tag(
    source: &str,
    start_byte: usize,
    end_byte: usize,
    line: Option<usize>,
    new_tag: &str,
) -> Result<SurgicalEditResult, String> {
    if end_byte > start_byte {
        return apply_tag_selection(source, start_byte, end_byte, new_tag);
    }

    let clean_new = new_tag.trim().trim_start_matches('#');
    let lens = extract_document_lens(source);
    let tag_vals: Vec<_> = lens
        .in_code_values
        .iter()
        .filter(|v| v.kind == InCodeTokenKind::SymbolTag || v.raw_text.starts_with('#'))
        .collect();

    let matched = if let Some(l) = line.filter(|&l| l > 0) {
        tag_vals
            .iter()
            .find(|v| v.span.line == l)
            .or_else(|| tag_vals.iter().find(|v| v.span.line == l + 1))
            .copied()
    } else {
        tag_vals
            .iter()
            .find(|v| {
                v.allowed_tags
                    .iter()
                    .any(|t| t.trim_start_matches('#').eq_ignore_ascii_case(clean_new))
            })
            .or_else(|| tag_vals.first())
            .copied()
    };

    if let Some(target) = matched {
        return apply_tag_selection(
            source,
            target.span.start_byte,
            target.span.end_byte,
            new_tag,
        );
    }

    if let Some(hash_idx) = source.find('#') {
        let mut end = hash_idx + 1;
        let bytes = source.as_bytes();
        while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
            end += 1;
        }
        if end > hash_idx + 1 {
            return apply_tag_selection(source, hash_idx, end, new_tag);
        }
    }

    Err(String::from("No #tag token found in script to replace"))
}

#[cfg(test)]
mod tests {
    use crate::{
        ffi::StudioBridgeResponse,
        ffi_studio_events::handle_dispatch_studio_event,
        ffi_studio_state::{
            StudioDomainEvent, apply_new_source_and_persist, build_studio_inner_state,
        },
        runtime::SampleBuffer,
    };

    #[test]
    fn render_comp_takes_ffi_event_deserializes_and_writes_comp_into_song() {
        let tmp = std::env::temp_dir().join(format!(
            "tona_render_comp_ffi_test_{}",
            crate::collab::current_unix_ms()
        ));
        let mut state = build_studio_inner_state(48_000.0, tmp.clone());
        let src = "bpm: 120\nvox = Audio(in: 1)\n\nsong {\n    vox 1 \"audio/rec/vox_take1.wav\" dur: 4beats\n}\n";
        let init_resp = apply_new_source_and_persist(&mut state, String::from(src), false, "init");
        assert!(!matches!(init_resp, StudioBridgeResponse::Error { .. }));

        let make_take = |amp: f32| -> SampleBuffer {
            let frames = 48_000usize;
            let mut data = Vec::with_capacity(frames * 2);
            for _ in 0..frames {
                data.push(amp);
                data.push(amp);
            }
            SampleBuffer {
                data,
                sample_rate: 48_000.0,
                channels: 2,
                slices: Vec::new(),
            }
        };
        state
            .runtime
            .sample_bank
            .insert(String::from("audio/rec/vox_take1.wav"), make_take(0.3));
        state
            .runtime
            .sample_bank
            .insert(String::from("audio/rec/vox_take2.wav"), make_take(0.7));

        let payload = r#"{
            "event_kind": "render_comp_takes",
            "track_id": "vox",
            "comp_path": "audio/rec/vox_comp1.wav",
            "crossfade_ms": 4.0,
            "segments": [
                {
                    "take_path": "audio/rec/vox_take1.wav",
                    "take_id": "take1",
                    "start_beat": 0.0,
                    "end_beat": 1.0,
                    "source_offset_beats": 0.0
                },
                {
                    "take_path": "audio/rec/vox_take2.wav",
                    "take_id": "take2",
                    "start_beat": 1.0,
                    "end_beat": 2.0,
                    "source_offset_beats": 0.0
                }
            ]
        }"#;
        let event: StudioDomainEvent =
            serde_json::from_str(payload).expect("deserialize render_comp_takes payload");
        assert!(matches!(event, StudioDomainEvent::RenderCompTakes { .. }));

        let resp = handle_dispatch_studio_event(&mut state, event);
        match resp {
            StudioBridgeResponse::DocumentUpdated {
                code, studio_state, ..
            } => {
                assert!(
                    code.contains("\"audio/rec/vox_comp1.wav\""),
                    "Expected rendered comp path in updated source:\n{code}"
                );
                let snap = studio_state.expect("studio_state snapshot present");
                assert!(
                    snap.metadata
                        .sample_cas_refs
                        .contains_key("audio/rec/vox_comp1.wav"),
                    "Expected CAS ref for audio/rec/vox_comp1.wav"
                );
            }
            other => panic!("Expected DocumentUpdated, got: {other:?}"),
        }
        assert!(tmp.join("audio/rec/vox_comp1.wav").exists());

        let empty_event: StudioDomainEvent = serde_json::from_str(
            r#"{"event_kind":"render_comp_takes","track_id":"vox","segments":[]}"#,
        )
        .expect("deserialize empty render_comp_takes");
        let err_resp = handle_dispatch_studio_event(&mut state, empty_event);
        assert!(
            matches!(err_resp, StudioBridgeResponse::Error { .. }),
            "Empty segments must return Error, got: {err_resp:?}"
        );

        std::fs::remove_dir_all(&tmp).expect("cleanup render_comp_takes temp dir");
    }

    #[test]
    fn audio_clip_timeline_and_property_events_mutate_and_hydrate_metadata_via_ffi() {
        let tmp = std::env::temp_dir().join(format!(
            "tona_audio_timeline_ffi_test_{}",
            crate::collab::current_unix_ms()
        ));
        let mut state = build_studio_inner_state(44_100.0, tmp.clone());
        let src = "bpm: 120\nlead = PolySynth()\nvox = Audio()\nmix {\n    lead 0db\n    vox 0db\n}\n#main 4bars {\n    lead [C4 _ E4 _]\n}\n";
        let init_resp = apply_new_source_and_persist(&mut state, String::from(src), false, "init");
        assert!(!matches!(init_resp, StudioBridgeResponse::Error { .. }));

        // 1. Place single audio clip on existing Audio() track `vox` at beat 8 (bar 3)
        let place_ev: StudioDomainEvent = serde_json::from_str(
            r#"{
                "event_kind": "place_audio_clip_on_timeline",
                "track_id": "vox",
                "start_beat": 8.0,
                "sample_path": "audio/take1.wav",
                "duration_beats": 16.0
            }"#,
        )
        .expect("deserialize place_audio_clip_on_timeline");
        let resp1 = handle_dispatch_studio_event(&mut state, place_ev);
        assert!(
            matches!(resp1, StudioBridgeResponse::DocumentUpdated { ref code, .. } if code.contains("\"audio/take1.wav\"") && !code.contains("take1 = Audio()")),
            "Expected clip placed on existing vox track, got: {resp1:?}"
        );

        // 2. Update audio clip properties via FFI
        let prop_ev: StudioDomainEvent = serde_json::from_str(
            r##"{
                "event_kind": "update_audio_clip_properties",
                "track_id": "vox",
                "clip_id": "take1.wav",
                "clip_label": "audio/take1.wav",
                "start_beat": 8.0,
                "warp_mode": "#complex_pro",
                "source_bpm": 118.0,
                "pitch_semitones": 3.0,
                "reverse": true,
                "loop_enabled": true,
                "loop_length_beats": 4.0
            }"##,
        )
        .expect("deserialize update_audio_clip_properties");
        let resp2 = handle_dispatch_studio_event(&mut state, prop_ev);
        match resp2 {
            StudioBridgeResponse::DocumentUpdated {
                code, studio_state, ..
            } => {
                assert!(code.contains("warp: #complex_pro"), "Missing warp:\n{code}");
                assert!(code.contains("bpm: 118"), "Missing bpm:\n{code}");
                assert!(
                    code.contains("pitch: +3semitones"),
                    "Missing pitch:\n{code}"
                );
                assert!(code.contains("reverse"), "Missing reverse:\n{code}");
                assert!(code.contains("loop: 1bar"), "Missing loop:\n{code}");
                let snap = studio_state.expect("studio_state present");
                let vox_clips = snap
                    .metadata
                    .arrangement_clips
                    .get("vox")
                    .expect("vox clips hydrated");
                let take1 = vox_clips
                    .iter()
                    .find(|c| c.sample_path.as_deref() == Some("audio/take1.wav"))
                    .expect("take1 clip hydrated with sample_path");
                assert_eq!(take1.warp_mode.as_deref(), Some("#complex_pro"));
                assert_eq!(take1.clip_bpm, Some(118.0));
                assert_eq!(take1.pitch_semitones, Some(3.0));
                assert!(take1.is_reversed);
                assert_eq!(take1.loop_enabled, Some(true));
            }
            other => panic!("Expected DocumentUpdated, got: {other:?}"),
        }

        // 3. Place multi-stem audio clips via FFI
        let multi_ev: StudioDomainEvent = serde_json::from_str(
            r#"{
                "event_kind": "place_multi_stem_audio_clips",
                "start_beat": 4.0,
                "stems": [
                    { "sample_path": "stems/drums_stem.wav", "duration_beats": 8.0 },
                    { "sample_path": "stems/bass_stem.wav", "duration_beats": 8.0 }
                ]
            }"#,
        )
        .expect("deserialize place_multi_stem_audio_clips");
        let resp3 = handle_dispatch_studio_event(&mut state, multi_ev);
        assert!(
            matches!(resp3, StudioBridgeResponse::DocumentUpdated { ref code, .. } if code.contains("drums_stem = Audio()") && code.contains("bass_stem = Audio()")),
            "Expected multi-stem Audio() tracks, got: {resp3:?}"
        );

        std::fs::remove_dir_all(&tmp).expect("cleanup audio_timeline_ffi temp dir");
    }
}
