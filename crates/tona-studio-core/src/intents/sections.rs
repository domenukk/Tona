use alloc::{format, string::String};

use tona_studio_protocol::{ids::SectionId, intent::StudioIntent};

use crate::{
    intents::{DomainKind, Reject, StateDelta},
    state::{SectionState, StudioState},
};

/// Handles song section and arrangement structure intents.
///
/// # Errors
/// Returns [`Reject`] if section ID is not found or length is invalid.
pub fn handle_sections_intent(
    state: &mut StudioState,
    intent: StudioIntent,
) -> Result<StateDelta, Reject> {
    match intent {
        StudioIntent::AddSection { name, length_bars } => add_section(state, name, length_bars),
        StudioIntent::ResizeSection {
            section_id,
            new_length_bars,
        } => resize_section(state, section_id, new_length_bars),
        StudioIntent::RenameSection {
            section_id,
            new_name,
        } => rename_section(state, section_id, new_name),
        StudioIntent::DuplicateSection { section_id } => duplicate_section(state, section_id),
        StudioIntent::DeleteSection { section_id } => delete_section(state, section_id),
        _ => Err(Reject::bad_request("Unsupported sections intent")),
    }
}

#[cfg(feature = "tonalang")]
fn beats_per_bar_from_time_signature(time_signature: (u8, u8)) -> f64 {
    let (numerator, denominator) = time_signature;
    if denominator == 0 || numerator == 0 {
        4.0
    } else {
        f64::from(numerator) * 4.0 / f64::from(denominator)
    }
}

/// Commits recorded Live Session `(track, beat, section_name, dur)` spans into canonical
/// `song { }` track rows using `time_signature` meter (`SPEC.md` §16.3, `M39.7`).
#[cfg(feature = "tonalang")]
#[must_use]
pub fn commit_session_recording_spans_to_source(
    source: &str,
    spans: &[tonalang::runtime::live_control::SessionRecordingSpan],
    time_signature: (u8, u8),
) -> String {
    let bpb = beats_per_bar_from_time_signature(time_signature);
    tonalang::runtime::live_control::commit_session_spans_to_source(source, spans, bpb)
}

/// Bakes a performed Master Punch-In FX gesture at the real live playhead beat (`live_beat`)
/// into canonical `song { }` marker + `MasterBus` automation rows (`M39.7`).
///
/// # Errors
/// Returns [`Reject`] if `fx_slug` does not match a recognized [`tonalang::runtime::PunchInFxKind`].
#[cfg(feature = "tonalang")]
pub fn bake_punch_in_fx_at_beat_in_source(
    source: &str,
    fx_slug: &str,
    live_beat: f64,
    time_signature: (u8, u8),
    dur_beats: f64,
    intensity: f32,
) -> Result<String, Reject> {
    let Some(fx) = tonalang::runtime::PunchInFxKind::from_wire_slug(fx_slug) else {
        return Err(Reject::bad_request(format!(
            "Unknown Punch-In FX slug '{fx_slug}'"
        )));
    };
    let bpb = beats_per_bar_from_time_signature(time_signature);
    Ok(tonalang::runtime::live_control::bake_punch_in_to_source(
        source, fx, live_beat, bpb, dur_beats, intensity,
    ))
}

/// Inserts or updates a distinct scene follow action (`next`, `repeat`, `random`, `first`,
/// `stop`, `back`, or `#section`) inside `live { }` without collapsing actions to `next` (`M39.7`).
#[cfg(feature = "tonalang")]
#[must_use]
pub fn upsert_distinct_follow_action_in_source(
    source: &str,
    section_name: &str,
    action_label: &str,
) -> String {
    tonalang::runtime::live_control::upsert_distinct_follow_action_in_source(
        source,
        section_name,
        action_label,
    )
}

fn add_section(
    state: &mut StudioState,
    name: String,
    length_bars: f64,
) -> Result<StateDelta, Reject> {
    if length_bars <= 0.0 {
        return Err(Reject::bad_request(
            "Section length must be greater than zero",
        ));
    }
    #[cfg(feature = "tonalang")]
    let candidate_code = if state.code_text.is_empty() {
        None
    } else {
        match tonalang::lens::add_section_in_script(&state.code_text, &name, length_bars) {
            Ok(edit) => {
                crate::intents::validate_ui_intent_candidate_source_against_with_workspace(
                    &state.code_text,
                    &edit.new_source,
                    &state.workspace_files,
                )?;
                Some(edit.new_source)
            }
            Err(err) if err.contains("already exists") => None,
            Err(err) => return Err(Reject::new(422, err)),
        }
    };

    let section_id = state.next_section_id();
    state
        .sections
        .push(SectionState::new(section_id, name.clone(), length_bars));
    #[cfg(feature = "tonalang")]
    if let Some(new_code) = candidate_code {
        state.code_text = new_code;
        crate::intents::sync_state_from_code_lens(state);
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Added section {section_id} '{name}' length {length_bars} bars"),
        DomainKind::Sections,
    ))
}

fn resize_section(
    state: &mut StudioState,
    section_id: SectionId,
    new_length_bars: f64,
) -> Result<StateDelta, Reject> {
    if new_length_bars <= 0.0 {
        return Err(Reject::bad_request(
            "Section length must be greater than zero",
        ));
    }
    let idx = state
        .sections
        .iter()
        .position(|s| s.id == section_id)
        .ok_or_else(|| Reject::not_found(format!("Section {section_id} not found")))?;

    #[cfg(feature = "tonalang")]
    let candidate_code = if crate::intents::mixer::has_parseable_script(&state.code_text) {
        let bpb = beats_per_bar_from_time_signature(state.transport.time_signature);
        let target_beats = new_length_bars * bpb;
        let lens = tonalang::lens::extract_document_lens(&state.code_text);
        if idx < lens.sections.len() {
            let next_source = if (bpb - 4.0).abs() > 1e-6 && (target_beats % 4.0).abs() < 1e-4 {
                let dur_span = lens.sections[idx].duration_span.as_ref().ok_or_else(|| {
                    Reject::new(
                        422,
                        format!(
                            "Section '{}' does not have a duration header",
                            lens.sections[idx].name
                        ),
                    )
                })?;
                let clamped = target_beats.max(1.0);
                let rep = if (clamped - 1.0).abs() < 1e-4 {
                    String::from("1beat")
                } else if (clamped - clamped.round()).abs() < 1e-4 {
                    format!("{}beats", clamped.round() as i64)
                } else {
                    format!("{clamped}beats")
                };
                let mut edited = state.code_text.clone();
                edited.replace_range(dur_span.start_byte..dur_span.end_byte, &rep);
                tonalang::formatter::format_script(&edited)
            } else {
                let edit =
                    tonalang::lens::resize_section_beats(&state.code_text, idx, target_beats)
                        .map_err(|err| Reject::new(422, err))?;
                edit.new_source
            };
            crate::intents::validate_ui_intent_candidate_source_against_with_workspace(
                &state.code_text,
                &next_source,
                &state.workspace_files,
            )?;
            Some(next_source)
        } else {
            None
        }
    } else {
        None
    };

    state.sections[idx].length_bars = new_length_bars;
    #[cfg(feature = "tonalang")]
    if let Some(new_code) = candidate_code {
        state.code_text = new_code;
        crate::intents::sync_state_from_code_lens(state);
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Resized section {section_id} to {new_length_bars} bars"),
        DomainKind::Sections,
    ))
}

fn rename_section(
    state: &mut StudioState,
    section_id: SectionId,
    new_name: String,
) -> Result<StateDelta, Reject> {
    if new_name.trim().is_empty() {
        return Err(Reject::bad_request("Section name must not be empty"));
    }
    let idx = state
        .sections
        .iter()
        .position(|s| s.id == section_id)
        .ok_or_else(|| Reject::not_found(format!("Section {section_id} not found")))?;

    #[cfg(feature = "tonalang")]
    let candidate_code = if state.code_text.is_empty() {
        None
    } else {
        let old_name = state.sections[idx].name.clone();
        let length_bars = state.sections[idx].length_bars;
        let new_slug = tonalang::lens::sanitize_section_slug(&new_name);
        let next_code = match tonalang::lens::rename_section_in_script(
            &state.code_text,
            &old_name,
            &new_slug,
        ) {
            Ok(edit) => edit.new_source,
            Err(err) if err.contains("not found") => {
                append_new_section_block(&state.code_text, &new_slug, length_bars)
            }
            Err(err) => {
                if crate::intents::mixer::has_parseable_script(&state.code_text) {
                    return Err(Reject::new(422, err));
                }
                append_new_section_block(&state.code_text, &new_slug, length_bars)
            }
        };
        crate::intents::validate_ui_intent_candidate_source_against_with_workspace(
            &state.code_text,
            &next_code,
            &state.workspace_files,
        )?;
        Some(next_code)
    };

    state.sections[idx].name.clone_from(&new_name);
    #[cfg(feature = "tonalang")]
    if let Some(new_code) = candidate_code {
        state.code_text = new_code;
        crate::intents::sync_state_from_code_lens(state);
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Renamed section {section_id} to '{new_name}'"),
        DomainKind::Sections,
    ))
}

#[cfg(feature = "tonalang")]
fn append_new_section_block(source: &str, new_slug: &str, length_bars: f64) -> String {
    match tonalang::lens::add_section_in_script(source, new_slug, length_bars) {
        Ok(edit) => edit.new_source,
        Err(_err) => {
            use core::fmt::Write as _;
            let mut updated = String::from(source);
            if !updated.ends_with('\n') {
                updated.push('\n');
            }
            let unit = if (length_bars - 1.0).abs() < 1e-4 {
                "bar"
            } else {
                "bars"
            };
            if writeln!(updated, "\n#{new_slug} {length_bars}{unit} {{\n}}").is_err() {
                unreachable!("String::write_fmt is infallible");
            }
            tonalang::formatter::format_script(&updated)
        }
    }
}

fn duplicate_section(state: &mut StudioState, section_id: SectionId) -> Result<StateDelta, Reject> {
    let idx = state
        .sections
        .iter()
        .position(|s| s.id == section_id)
        .ok_or_else(|| Reject::not_found(format!("Section {section_id} not found")))?;
    let orig = state.sections[idx].clone();
    let copy_name = format!("{} (copy)", orig.name);

    #[cfg(feature = "tonalang")]
    let candidate_code = if crate::intents::mixer::has_parseable_script(&state.code_text) {
        let lens = tonalang::lens::extract_document_lens(&state.code_text);
        if idx < lens.sections.len() {
            let copy_slug = tonalang::lens::sanitize_section_slug(&copy_name);
            let edit = tonalang::lens::duplicate_section(&state.code_text, idx, &copy_slug)
                .map_err(|err| Reject::new(422, err))?;
            crate::intents::validate_ui_intent_candidate_source_against_with_workspace(
                &state.code_text,
                &edit.new_source,
                &state.workspace_files,
            )?;
            Some(edit.new_source)
        } else {
            None
        }
    } else {
        None
    };

    let new_id = state.next_section_id();
    let dup = SectionState::new(new_id, copy_name, orig.length_bars);
    state.sections.insert(idx + 1, dup);
    #[cfg(feature = "tonalang")]
    if let Some(new_code) = candidate_code {
        state.code_text = new_code;
        crate::intents::sync_state_from_code_lens(state);
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Duplicated section {section_id} to new section {new_id}"),
        DomainKind::Sections,
    ))
}

fn delete_section(state: &mut StudioState, section_id: SectionId) -> Result<StateDelta, Reject> {
    let idx = state
        .sections
        .iter()
        .position(|s| s.id == section_id)
        .ok_or_else(|| Reject::not_found(format!("Section {section_id} not found")))?;
    #[cfg(feature = "tonalang")]
    let target_name = state.sections[idx].name.clone();

    #[cfg(feature = "tonalang")]
    let candidate_code = if state.code_text.is_empty() {
        None
    } else {
        let query = if target_name.trim().is_empty() {
            format!("{idx}")
        } else {
            target_name
        };
        match tonalang::lens::delete_section_in_script(&state.code_text, &query) {
            Ok(edit) => {
                crate::intents::validate_ui_intent_candidate_source_against_with_workspace(
                    &state.code_text,
                    &edit.new_source,
                    &state.workspace_files,
                )?;
                Some(edit.new_source)
            }
            Err(err) if err.contains("not found") => None,
            Err(err) => return Err(Reject::new(422, err)),
        }
    };

    let removed = state.sections.remove(idx);
    #[cfg(feature = "tonalang")]
    if let Some(new_code) = candidate_code {
        state.code_text = new_code;
        crate::intents::sync_state_from_code_lens(state);
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Deleted section {section_id} '{}'", removed.name),
        DomainKind::Sections,
    ))
}

#[cfg(all(test, feature = "tonalang"))]
mod tests {
    use alloc::string::String;

    use tona_studio_protocol::intent::StudioIntent;

    use crate::{StudioCore, intents::reduce_intent, state::StudioState};

    #[test]
    fn test_m27_2_rename_section_token_safe_preserves_drop_out_ident_comments_and_strings() {
        let initial = "\
// Keep #drop and drop_out untouched in comments
bpm: 128
drop_synth = Sample(\"drop.wav\")
#drop 4bars {
    drop_synth [C4 _ E4 _]
}
#drop_out 4bars {
    drop_synth [G3 _ _ _]
}
live {
    #drop 4bars then #drop_out
}
song {
    #drop
    #drop_out
    drop_synth 1 #drop dur: 4bars
}
";
        let mut core = StudioCore::new();
        core.apply_intent(StudioIntent::EditCodeText {
            new_text: String::from(initial),
        })
        .expect("seed script");

        let drop_sec_id = core
            .state()
            .sections
            .iter()
            .find(|s| s.name == "drop")
            .expect("drop section")
            .id;

        core.apply_intent(StudioIntent::RenameSection {
            section_id: drop_sec_id,
            new_name: String::from("climax"),
        })
        .expect("RenameSection #drop -> #climax");

        let code = &core.state().code_text;
        assert!(
            code.contains("// Keep #drop and drop_out untouched in comments"),
            "comment must not be mutated: {code}"
        );
        assert!(
            code.contains("drop_synth = Sample(\"drop.wav\")"),
            "track ident and string literal must not be mutated: {code}"
        );
        assert!(
            code.contains("#climax 4bars"),
            "target section header must become #climax: {code}"
        );
        assert!(
            code.contains("#drop_out 4bars") && !code.contains("#climax_out"),
            "#drop_out must never be corrupted to #climax_out: {code}"
        );
        assert!(
            code.contains("#climax  4bars then #drop_out"),
            "live block must update #climax while keeping #drop_out: {code}"
        );
        assert!(
            code.contains("drop_synth  1  #climax  dur: 4bars"),
            "song clip reference must update #drop -> #climax while keeping drop_synth: {code}"
        );
        assert_eq!(
            tonalang::formatter::format_script(code),
            *code,
            "RenameSection output must be tona_fmt idempotent"
        );
    }

    #[test]
    fn test_m27_2_resize_section_uses_dynamic_3_4_meter_and_duplicate_section_updates_code() {
        let initial = "\
meter: 3/4
bpm: 120
lead = Saw()
#waltz 4bars {
    lead [C4 E4 G4]
}
";
        let mut core = StudioCore::new();
        core.apply_intent(StudioIntent::EditCodeText {
            new_text: String::from(initial),
        })
        .expect("seed 3/4 script");
        assert_eq!(core.state().transport.time_signature, (3, 4));

        let waltz_id = core.state().sections[0].id;
        core.apply_intent(StudioIntent::ResizeSection {
            section_id: waltz_id,
            new_length_bars: 2.0,
        })
        .expect("ResizeSection 2 bars in 3/4");

        let lens = tonalang::lens::extract_document_lens(&core.state().code_text);
        assert!(
            core.state().code_text.contains("6beats")
                && (lens.sections[0].duration_beats - 6.0).abs() < 1e-4,
            "2 bars in 3/4 meter must equal 6.0 beats ('6beats') in code_text, got {} in:\n{}",
            lens.sections[0].duration_beats,
            core.state().code_text
        );

        let before_dup = core.state().code_text.clone();
        core.apply_intent(StudioIntent::DuplicateSection {
            section_id: waltz_id,
        })
        .expect("DuplicateSection must succeed and update code_text");
        assert_ne!(
            core.state().code_text,
            before_dup,
            "DuplicateSection must lower to code_text instead of silently dropping lens error"
        );
        assert!(
            core.state().code_text.contains("#waltz_copy"),
            "Duplicated section slug must be valid #waltz_copy:\n{}",
            core.state().code_text
        );
    }

    #[test]
    fn test_m27_2_failed_lens_or_candidate_validation_returns_err_without_desyncing_state() {
        let initial = "\
bpm: 128
kick = Drum(#kick)
#intro 4bars {
    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
}
mix {
    kick 0db
}
";
        let mut state = StudioState::new();
        reduce_intent(
            &mut state,
            StudioIntent::EditCodeText {
                new_text: String::from(initial),
            },
        )
        .expect("seed script");

        let kick_id = state
            .tracks
            .iter()
            .find(|t| t.name == "kick")
            .expect("kick track")
            .id;
        let snapshot_before = state.clone();

        // 1. Out-of-bounds Euclidean steps (> 64) fails lens::set_drum_euclidean_with_rotation:
        // must return Err and leave StudioState completely untouched!
        let euclid_err = reduce_intent(
            &mut state,
            StudioIntent::SetDrumEuclid {
                track_id: kick_id,
                pattern_index: 0,
                voice: 0,
                hits: 5,
                steps: 128,
                rotation: 0,
            },
        );
        assert!(
            euclid_err.is_err(),
            "Out-of-bounds SetDrumEuclid (steps=128 > 64) must return Err instead of silently dropping lens error"
        );
        assert_eq!(
            state, snapshot_before,
            "StudioState must remain 100% synchronized with code_text on failed lens intent"
        );

        // 2. Invalid color syntax injection in SetTrackColor must fail candidate validation
        // and leave StudioState untouched!
        let color_err = reduce_intent(
            &mut state,
            StudioIntent::SetTrackColor {
                track_id: kick_id,
                color_hex: String::from("broken ) { }"),
            },
        );
        assert!(
            color_err.is_err(),
            "Invalid candidate source in SetTrackColor must be rejected by validate_ui_intent_candidate_source"
        );
        assert_eq!(
            state, snapshot_before,
            "StudioState must roll back / stay unmutated when candidate source validation fails"
        );
    }
}
