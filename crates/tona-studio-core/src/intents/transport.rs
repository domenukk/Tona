use alloc::format;

use tona_studio_protocol::{ids::Beat, intent::StudioIntent};

use crate::{
    intents::{DomainKind, Reject, StateDelta},
    state::StudioState,
};

/// Handles transport, tempo, loop region, and timing intents.
///
/// # Errors
/// Returns [`Reject`] if tempo BPM or loop bounds are invalid.
pub fn handle_transport_intent(
    state: &mut StudioState,
    intent: StudioIntent,
) -> Result<StateDelta, Reject> {
    match intent {
        StudioIntent::SetLoopRegion { start, end } => set_loop_region(state, start, end),
        StudioIntent::ToggleLoop { enabled } => {
            let new_val = enabled.unwrap_or(!state.transport.loop_enabled);
            #[cfg(feature = "tonalang")]
            let candidate_code = sync_toggle_loop_in_code(state, new_val)?;
            #[cfg(not(feature = "tonalang"))]
            let candidate_code: Option<alloc::string::String> = None;
            Ok(commit_toggle_loop(state, new_val, candidate_code))
        }
        StudioIntent::SetTempoBpm { bpm } => set_tempo_bpm(state, bpm),
        StudioIntent::SetTimeSignature {
            numerator,
            denominator,
        } => set_time_signature(state, numerator, denominator),
        _ => Err(Reject::bad_request("Unsupported transport intent")),
    }
}

fn set_loop_region(state: &mut StudioState, start: Beat, end: Beat) -> Result<StateDelta, Reject> {
    if start.0 < 0.0 || end.0 < start.0 {
        return Err(Reject::bad_request(
            "Loop region bounds invalid: start must be >= 0 and <= end",
        ));
    }
    #[cfg(feature = "tonalang")]
    let candidate_code = if !state.code_text.is_empty() && end.0 > start.0 {
        let lens = tonalang::lens::extract_document_lens_arc(&state.code_text);
        if let Some(updated) = tonalang::lens::workspace::update_song_loop_region_in_source(
            &state.code_text,
            &lens,
            start.0,
            end.0,
            true,
        ) {
            crate::intents::validate_ui_intent_candidate_source_against_with_workspace(
                &state.code_text,
                &updated,
                &state.workspace_files,
            )?;
            Some(updated)
        } else {
            None
        }
    } else {
        None
    };

    state.transport.loop_region = (start, end);
    #[cfg(feature = "tonalang")]
    if let Some(new_code) = candidate_code {
        state.code_text = new_code;
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Set loop region to [{start}..{end}]"),
        DomainKind::Transport,
    ))
}

#[cfg(feature = "tonalang")]
fn sync_toggle_loop_in_code(
    state: &StudioState,
    new_val: bool,
) -> Result<Option<alloc::string::String>, Reject> {
    if state.code_text.is_empty() {
        return Ok(None);
    }
    let bpb = tonalang::lens::workspace::extract_source_beats_per_bar(&state.code_text).max(0.25);
    let (start, end) = state.transport.loop_region;
    let eff_end = if end.0 > start.0 {
        end.0
    } else {
        start.0 + 4.0 * bpb
    };
    let lens = tonalang::lens::extract_document_lens(&state.code_text);
    let Some(updated) = tonalang::lens::workspace::update_song_loop_region_in_source(
        &state.code_text,
        &lens,
        start.0,
        eff_end,
        new_val,
    ) else {
        return Ok(None);
    };
    crate::intents::validate_ui_intent_candidate_source_against_with_workspace(
        &state.code_text,
        &updated,
        &state.workspace_files,
    )?;
    Ok(Some(updated))
}

fn commit_toggle_loop(
    state: &mut StudioState,
    new_val: bool,
    candidate_code: Option<alloc::string::String>,
) -> StateDelta {
    state.transport.loop_enabled = new_val;
    #[cfg(feature = "tonalang")]
    if let Some(new_code) = candidate_code {
        state.code_text = new_code;
    }
    #[cfg(not(feature = "tonalang"))]
    {
        _ = candidate_code;
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    StateDelta::new(
        op_id,
        format!("Set loop enabled to {new_val}"),
        DomainKind::Transport,
    )
}

fn set_tempo_bpm(state: &mut StudioState, bpm: f64) -> Result<StateDelta, Reject> {
    if !(1.0..=999.0).contains(&bpm) {
        return Err(Reject::bad_request(
            "Tempo BPM must be between 1.0 and 999.0",
        ));
    }
    #[cfg(feature = "tonalang")]
    let candidate_code = if state.code_text.is_empty() {
        None
    } else {
        let lens = tonalang::lens::extract_document_lens_arc(&state.code_text);
        if let Some(target) = lens.in_code_values.iter().find(|v| {
            v.owner_id == "global"
                && (v.param_name.eq_ignore_ascii_case("bpm")
                    || v.param_name.eq_ignore_ascii_case("tempo"))
        }) {
            let edit = tonalang::lens::apply_value_scrub(
                &state.code_text,
                target.span.start_byte,
                target.span.end_byte,
                bpm,
                target.unit.as_deref(),
            )
            .map_err(|err| Reject::new(422, err))?;
            crate::intents::validate_ui_intent_candidate_source_against(
                &state.code_text,
                &edit.new_source,
            )?;
            Some(edit.new_source)
        } else {
            None
        }
    };

    state.transport.bpm = bpm;
    #[cfg(feature = "tonalang")]
    if let Some(new_code) = candidate_code {
        state.code_text = new_code;
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Set tempo to {bpm:.2} BPM"),
        DomainKind::Transport,
    ))
}

fn set_time_signature(
    state: &mut StudioState,
    numerator: u8,
    denominator: u8,
) -> Result<StateDelta, Reject> {
    if numerator == 0 || denominator == 0 {
        return Err(Reject::bad_request(
            "Time signature numerator and denominator must be > 0",
        ));
    }
    #[cfg(feature = "tonalang")]
    let candidate_code = if state.code_text.is_empty() {
        None
    } else {
        let meter_line = format!("meter: {numerator}/{denominator}");
        let mut found = false;
        let updated_lines: alloc::vec::Vec<alloc::string::String> = state
            .code_text
            .lines()
            .map(|line| {
                let trimmed = line.trim_start();
                if !trimmed.starts_with("//")
                    && (trimmed.starts_with("meter:") || trimmed.starts_with("time_signature:"))
                {
                    found = true;
                    meter_line.clone()
                } else {
                    alloc::string::String::from(line)
                }
            })
            .collect();
        let next_code = if found {
            let mut joined = updated_lines.join("\n");
            if state.code_text.ends_with('\n') && !joined.ends_with('\n') {
                joined.push('\n');
            }
            joined
        } else {
            format!("{meter_line}\n{}", state.code_text)
        };
        crate::intents::validate_ui_intent_candidate_source_against(&state.code_text, &next_code)?;
        Some(next_code)
    };

    let (old_num, old_den) = state.transport.time_signature;
    let old_bpb = (f64::from(old_num.max(1)) * (4.0 / f64::from(old_den.max(1)))).clamp(0.5, 32.0);
    let new_bpb = (f64::from(numerator) * (4.0 / f64::from(denominator))).clamp(0.5, 32.0);
    if (old_bpb - new_bpb).abs() > 1e-6 {
        let (Beat(s), Beat(e)) = state.transport.loop_region;
        state.transport.loop_region =
            (Beat((s / old_bpb) * new_bpb), Beat((e / old_bpb) * new_bpb));
    }
    state.transport.time_signature = (numerator, denominator);
    #[cfg(feature = "tonalang")]
    if let Some(new_code) = candidate_code {
        state.code_text = new_code;
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Set time signature to {numerator}/{denominator}"),
        DomainKind::Transport,
    ))
}
