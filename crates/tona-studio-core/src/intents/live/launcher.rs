use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use tona_studio_protocol::{ids::Beat, server::StudioSlice};

use crate::{
    intents::{
        DomainKind, Reject, StateDelta,
        live::{
            GoTarget, LiveConsoleCommand, LoopTarget, find_scene_index, launch_clip_slot,
            launch_scene, resolve_section_span_beats, resolve_section_start_beat,
            return_to_arrangement, stop_clip_track,
        },
    },
    slices::{extract_live_slice, extract_transport_slice},
    state::StudioState,
};

/// Tokenizer for live console commands that respects double quotes for marker names.
fn tokenize_live_command(input: &str) -> Result<Vec<String>, String> {
    let mut tokens = Vec::new();
    let mut chars = input.chars().peekable();

    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }

        if c == '"' {
            chars.next();
            let mut s = String::new();
            let mut closed = false;
            for qc in chars.by_ref() {
                if qc == '"' {
                    closed = true;
                    break;
                }
                s.push(qc);
            }
            if !closed {
                return Err(String::from("Unterminated quoted string in live command"));
            }
            tokens.push(format!("\"{s}\""));
            continue;
        }

        let mut s = String::new();
        while let Some(&wc) = chars.peek() {
            if wc.is_whitespace() || wc == '"' {
                break;
            }
            s.push(wc);
            chars.next();
        }
        if !s.is_empty() {
            tokens.push(s);
        }
    }

    Ok(tokens)
}

/// Parses a live console command string (`SPEC.md` §16.2, Appendix A).
///
/// # Errors
/// Returns an error string if command syntax is invalid or unrecognized.
pub fn parse_live_command(input: &str) -> Result<LiveConsoleCommand, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(String::from("Empty live console command"));
    }

    let tokens = tokenize_live_command(trimmed)?;
    if tokens.is_empty() {
        return Err(String::from("Empty live console command"));
    }

    let verb = tokens[0].to_ascii_lowercase();
    match verb.as_str() {
        "play" => parse_play_command(&tokens[1..]),
        "stop" => parse_stop_command(&tokens[1..]),
        "go" => parse_go_command(&tokens[1..]),
        "loop" => parse_loop_command(&tokens[1..]),
        "back" => {
            if tokens.len() > 1 {
                return Err(String::from("'back' command takes no arguments"));
            }
            Ok(LiveConsoleCommand::Back)
        }
        "record" => parse_record_command(&tokens[1..]),
        _ => Err(format!("Unrecognized live console command: '{verb}'")),
    }
}

fn parse_play_command(args: &[String]) -> Result<LiveConsoleCommand, String> {
    if args.is_empty() {
        return Err(String::from("Expected section or track for 'play' command"));
    }

    let mut track = None;
    let mut section = None;
    let mut morph = None;
    let mut now = false;

    let mut idx = 0;
    while idx < args.len() {
        let arg = &args[idx];
        if arg.eq_ignore_ascii_case("now") {
            now = true;
            idx += 1;
        } else if arg.to_ascii_lowercase().starts_with("morph:") {
            let rest = &arg["morph:".len()..];
            if rest.is_empty() {
                idx += 1;
                if idx < args.len() {
                    morph = Some(args[idx].clone());
                    idx += 1;
                } else {
                    return Err(String::from("Expected duration after 'morph:'"));
                }
            } else {
                morph = Some(rest.to_string());
                idx += 1;
            }
        } else if let Some(sec) = arg.strip_prefix('#') {
            section = Some(sec.to_string());
            idx += 1;
        } else if section.is_none() && track.is_none() {
            if idx + 1 < args.len() && args[idx + 1].starts_with('#') {
                track = Some(arg.clone());
                section = Some(args[idx + 1].trim_start_matches('#').to_string());
                idx += 2;
            } else {
                section = Some(arg.clone());
                idx += 1;
            }
        } else {
            return Err(format!("Unexpected argument in 'play' command: '{arg}'"));
        }
    }

    let sec = section.ok_or_else(|| String::from("Missing section tag for 'play' command"))?;
    Ok(LiveConsoleCommand::Play {
        track,
        section: sec,
        morph,
        now,
    })
}

fn parse_stop_command(args: &[String]) -> Result<LiveConsoleCommand, String> {
    match args.len() {
        0 => Ok(LiveConsoleCommand::Stop { track: None }),
        1 => Ok(LiveConsoleCommand::Stop {
            track: Some(args[0].clone()),
        }),
        _ => Err(String::from(
            "Too many arguments for 'stop' command (expected 'stop' or 'stop <track>')",
        )),
    }
}

fn parse_go_command(args: &[String]) -> Result<LiveConsoleCommand, String> {
    if args.is_empty() {
        return Err(String::from("Expected target for 'go' command"));
    }

    let mut now = false;
    let target_raw = if args.len() >= 2 && args[args.len() - 1].eq_ignore_ascii_case("now") {
        now = true;
        &args[..args.len() - 1]
    } else {
        args
    };

    if target_raw.is_empty() {
        return Err(String::from("Expected target for 'go' command"));
    }

    let target_str = target_raw.join(" ");

    let target =
        if target_str.starts_with('"') && target_str.ends_with('"') && target_str.len() >= 2 {
            let inner = &target_str[1..target_str.len() - 1];
            GoTarget::Marker(inner.to_string())
        } else if let Some(sec) = target_str.strip_prefix('#') {
            GoTarget::Section(sec.to_string())
        } else if let Some(dot_idx) = target_str.find('.') {
            let bar_str = &target_str[..dot_idx];
            let beat_str = &target_str[dot_idx + 1..];
            let bar = bar_str
                .parse::<u32>()
                .map_err(|e| format!("Invalid bar in 'go': {e}"))?;
            let beat = beat_str
                .parse::<u32>()
                .map_err(|e| format!("Invalid beat in 'go': {e}"))?;
            GoTarget::BarBeat(bar, beat)
        } else if !target_str.is_empty() && target_str.bytes().all(|b| b.is_ascii_digit()) {
            let bar = target_str
                .parse::<u32>()
                .map_err(|e| format!("Invalid bar in 'go': {e}"))?;
            GoTarget::Bar(bar)
        } else {
            GoTarget::Marker(target_str)
        };

    Ok(LiveConsoleCommand::Go { target, now })
}

fn parse_loop_command(args: &[String]) -> Result<LiveConsoleCommand, String> {
    if args.is_empty() {
        return Err(String::from(
            "Expected argument for 'loop' command ('#section', '<start>..<end>', or 'off')",
        ));
    }

    let full_arg = args.join(" ");
    if full_arg.eq_ignore_ascii_case("off") {
        return Ok(LiveConsoleCommand::Loop {
            target: LoopTarget::Off,
        });
    }

    if let Some(sec) = full_arg.strip_prefix('#') {
        return Ok(LiveConsoleCommand::Loop {
            target: LoopTarget::Section(sec.to_string()),
        });
    }

    if let Some(dotdot) = full_arg.find("..") {
        let start_str = &full_arg[..dotdot];
        let end_str = &full_arg[dotdot + 2..];
        let start = start_str
            .trim()
            .parse::<f64>()
            .map_err(|e| format!("Invalid loop start bar: {e}"))?;
        let end = end_str
            .trim()
            .parse::<f64>()
            .map_err(|e| format!("Invalid loop end bar: {e}"))?;
        return Ok(LiveConsoleCommand::Loop {
            target: LoopTarget::Range(start, end),
        });
    }

    Ok(LiveConsoleCommand::Loop {
        target: LoopTarget::Section(full_arg),
    })
}

fn parse_record_command(args: &[String]) -> Result<LiveConsoleCommand, String> {
    match args.len() {
        0 => Ok(LiveConsoleCommand::Record { enabled: true }),
        1 if args[0].eq_ignore_ascii_case("off") => {
            Ok(LiveConsoleCommand::Record { enabled: false })
        }
        1 if args[0].eq_ignore_ascii_case("on") => Ok(LiveConsoleCommand::Record { enabled: true }),
        _ => Err(String::from(
            "Invalid argument for 'record' command (expected 'record' or 'record off')",
        )),
    }
}

/// Executes a live console command against [`StudioState`].
///
/// # Errors
/// Returns [`Reject`] if targets (track, marker, section) are not found or invalid.
pub fn execute_live_command(
    state: &mut StudioState,
    cmd: &LiveConsoleCommand,
) -> Result<StateDelta, Reject> {
    match cmd {
        LiveConsoleCommand::Play {
            track: None,
            section,
            ..
        } => {
            let scene_idx = find_scene_index(state, section)
                .ok_or_else(|| Reject::not_found(format!("Section '{section}' not found")))?;
            state.slice_versions.bump_live();
            let mut delta = launch_scene(state, scene_idx);
            delta.changed_slices = alloc::vec![StudioSlice::Live(extract_live_slice(state))];
            Ok(delta)
        }
        LiveConsoleCommand::Play {
            track: Some(track_name),
            section,
            ..
        } => {
            let track = state
                .tracks
                .iter()
                .find(|t| t.name.eq_ignore_ascii_case(track_name))
                .ok_or_else(|| Reject::not_found(format!("Track '{track_name}' not found")))?;
            let tid = track.id;
            let scene_idx = find_scene_index(state, section)
                .ok_or_else(|| Reject::not_found(format!("Section '{section}' not found")))?;
            state.slice_versions.bump_live();
            let mut delta = launch_clip_slot(state, tid, scene_idx)?;
            delta.changed_slices = alloc::vec![StudioSlice::Live(extract_live_slice(state))];
            Ok(delta)
        }
        LiveConsoleCommand::Stop {
            track: Some(track_name),
        } => {
            let track = state
                .tracks
                .iter()
                .find(|t| t.name.eq_ignore_ascii_case(track_name))
                .ok_or_else(|| Reject::not_found(format!("Track '{track_name}' not found")))?;
            state.slice_versions.bump_live();
            let mut delta = stop_clip_track(state, track.id)?;
            delta.changed_slices = alloc::vec![StudioSlice::Live(extract_live_slice(state))];
            Ok(delta)
        }
        LiveConsoleCommand::Stop { track: None } => {
            for track in &mut state.tracks {
                track.active_clip_slot = None;
                for slot in &mut track.clip_slots {
                    slot.is_playing = false;
                }
            }
            state.transport.is_playing = false;
            let op_id = state.next_op_id();
            state.bump_revision();
            state.slice_versions.bump_live();
            state.slice_versions.bump_transport();
            let mut delta = StateDelta::new(
                op_id,
                "Stopped live playback across all tracks",
                DomainKind::Live,
            );
            delta.changed_slices = alloc::vec![
                StudioSlice::Live(extract_live_slice(state)),
                StudioSlice::Transport(extract_transport_slice(state)),
            ];
            Ok(delta)
        }
        LiveConsoleCommand::Go { target, .. } => execute_go_target(state, target),
        LiveConsoleCommand::Loop { target } => execute_loop_target(state, target),
        LiveConsoleCommand::Back => {
            state.slice_versions.bump_live();
            let mut delta = return_to_arrangement(state, None)?;
            delta.changed_slices = alloc::vec![StudioSlice::Live(extract_live_slice(state))];
            Ok(delta)
        }
        LiveConsoleCommand::Record { enabled } => {
            let op_id = state.next_op_id();
            state.bump_revision();
            state.slice_versions.bump_live();
            let mut delta = StateDelta::new(
                op_id,
                format!(
                    "Live recording {}",
                    if *enabled { "enabled" } else { "disabled" }
                ),
                DomainKind::Live,
            );
            delta.changed_slices = alloc::vec![StudioSlice::Live(extract_live_slice(state))];
            Ok(delta)
        }
    }
}

fn execute_go_target(state: &mut StudioState, target: &GoTarget) -> Result<StateDelta, Reject> {
    let bpb = if state.transport.time_signature.0 == 0 {
        4.0
    } else {
        f64::from(state.transport.time_signature.0)
    };
    let target_pos = match target {
        GoTarget::Bar(bar) => Beat(f64::from(bar.saturating_sub(1)) * bpb),
        GoTarget::BarBeat(bar, beat) => {
            Beat(f64::from(bar.saturating_sub(1)) * bpb + f64::from(beat.saturating_sub(1)))
        }
        GoTarget::Marker(label) => {
            let marker = state
                .markers
                .iter()
                .find(|m| m.label.eq_ignore_ascii_case(label))
                .ok_or_else(|| Reject::not_found(format!("Marker '{label}' not found")))?;
            marker.position
        }
        GoTarget::Section(sec_name) => resolve_section_start_beat(state, sec_name)
            .ok_or_else(|| Reject::not_found(format!("Section '{sec_name}' not found")))?,
    };
    state.transport.playhead = target_pos;
    let op_id = state.next_op_id();
    state.bump_revision();
    state.slice_versions.bump_transport();
    state.slice_versions.bump_workspace();
    let mut delta = StateDelta::new(
        op_id,
        format!("Jumped transport playhead to {target_pos}"),
        DomainKind::Transport,
    );
    delta.changed_slices = alloc::vec![StudioSlice::Transport(extract_transport_slice(state))];
    Ok(delta)
}

#[cfg(feature = "tonalang")]
fn sync_live_loop_to_code(state: &mut StudioState) {
    if state.code_text.is_empty() {
        return;
    }
    let (start, end) = state.transport.loop_region;
    let eff_end = if end.0 > start.0 {
        end.0
    } else {
        start.0 + 16.0
    };
    let lens = tonalang::lens::extract_document_lens(&state.code_text);
    if let Some(updated) = tonalang::lens::workspace::update_song_loop_region_in_source(
        &state.code_text,
        &lens,
        start.0,
        eff_end,
        state.transport.loop_enabled,
    ) {
        state.code_text = updated;
    }
}

fn execute_loop_target(state: &mut StudioState, target: &LoopTarget) -> Result<StateDelta, Reject> {
    match target {
        LoopTarget::Off => {
            state.transport.loop_enabled = false;
            #[cfg(feature = "tonalang")]
            sync_live_loop_to_code(state);
            let op_id = state.next_op_id();
            state.bump_revision();
            state.slice_versions.bump_transport();
            let mut delta = StateDelta::new(op_id, "Loop disabled", DomainKind::Transport);
            delta.changed_slices =
                alloc::vec![StudioSlice::Transport(extract_transport_slice(state))];
            Ok(delta)
        }
        LoopTarget::Range(start_bar, end_bar) => {
            let bpb = if state.transport.time_signature.0 == 0 {
                4.0
            } else {
                f64::from(state.transport.time_signature.0)
            };
            let start_beat = Beat((start_bar - 1.0).max(0.0) * bpb);
            let end_beat = Beat((end_bar - 1.0).max(0.0) * bpb);
            state.transport.loop_region = (start_beat, end_beat);
            state.transport.loop_enabled = true;
            #[cfg(feature = "tonalang")]
            sync_live_loop_to_code(state);
            let op_id = state.next_op_id();
            state.bump_revision();
            state.slice_versions.bump_transport();
            let mut delta = StateDelta::new(
                op_id,
                format!("Set loop region to {start_beat}..{end_beat}"),
                DomainKind::Transport,
            );
            delta.changed_slices =
                alloc::vec![StudioSlice::Transport(extract_transport_slice(state))];
            Ok(delta)
        }
        LoopTarget::Section(sec_name) => {
            let (start_beat, end_beat) = resolve_section_span_beats(state, sec_name)
                .ok_or_else(|| Reject::not_found(format!("Section '{sec_name}' not found")))?;
            state.transport.loop_region = (start_beat, end_beat);
            state.transport.loop_enabled = true;
            #[cfg(feature = "tonalang")]
            sync_live_loop_to_code(state);
            let op_id = state.next_op_id();
            state.bump_revision();
            state.slice_versions.bump_transport();
            let mut delta = StateDelta::new(
                op_id,
                format!("Set loop region to section '{sec_name}' ({start_beat}..{end_beat})"),
                DomainKind::Transport,
            );
            delta.changed_slices =
                alloc::vec![StudioSlice::Transport(extract_transport_slice(state))];
            Ok(delta)
        }
    }
}

/// Parses and executes a live console command string against [`StudioState`].
///
/// # Errors
/// Returns [`Reject`] if parsing fails or command target is not found.
pub fn execute_live_command_str(
    state: &mut StudioState,
    input: &str,
) -> Result<StateDelta, Reject> {
    let cmd = parse_live_command(input).map_err(Reject::bad_request)?;
    execute_live_command(state, &cmd)
}
