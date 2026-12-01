//! Integration verification suite for `M40.4`:
//! 1. Schema-valid Live 12 `.als` with globally unique monotonic `Id`s, `<ReturnTrack>`,
//!    `<MasterTrack>`, `<PreHearTrack>`, `<SendsPre>`, `<Scenes>`, positioned `song {}` clips,
//!    `<SampleRef><FileRef>` + `<WarpMarkers>`, mapped `<Devices>`, and `<AutomationEnvelopes>`.
//! 2. High-fidelity non-destructive `.mid` SMF import (both Replace and Append modes) preserving
//!    `FF 58` meter, `FF 59` key signature, `FF 51` tempo map, CC64 sustain pedal durations,
//!    pitch-bend & CC1 modulation envelopes, GM Channel 10 drum kit voices, triplet grids,
//!    fractional-beat `nudge:`, and full multi-bar sections with `0` compile errors.
//! 3. Unclipped full-song video duration (`> 120s`), script-driven `VideoOut` shader rendering,
//!    and exact multi-second animated `GIF89a` frame counts & GCE centisecond timing.

use std::collections::BTreeSet;

use tona_video::inspect_gif89a_bytes;
use tonalang::{
    compile,
    ffi::{StudioBridgeRequest, StudioBridgeResponse, TonaNativeStudioInstance},
    ffi_offline_render::parse_ableton_als_to_source,
    ffi_video::compute_full_song_video_duration_seconds,
    formatter::format_script,
    types::constants::{EVENT_AUTOMATE, EVENT_NOTE_ON, PARAM_DURATION_BEATS, SEVERITY_ERROR},
    workspace::{
        TonaWorkspace, append_midi_smf_to_source, decompress_ableton_als_bytes,
        export_workspace_to_ableton_als_bytes, import_midi_smf_to_source,
        import_midi_smf_to_workspace,
    },
};

fn push_vlq(buf: &mut Vec<u8>, mut val: u32) {
    let mut tmp = [0_u8; 5];
    let mut n = 1usize;
    tmp[0] = (val & 0x7F) as u8;
    val >>= 7;
    while val > 0 {
        tmp[n] = ((val & 0x7F) as u8) | 0x80;
        val >>= 7;
        n += 1;
    }
    for i in (0..n).rev() {
        buf.push(tmp[i]);
    }
}

fn build_smf_type1(ppqn: u16, tracks: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"MThd");
    out.extend_from_slice(&6_u32.to_be_bytes());
    out.extend_from_slice(&1_u16.to_be_bytes());
    out.extend_from_slice(&(tracks.len() as u16).to_be_bytes());
    out.extend_from_slice(&ppqn.to_be_bytes());
    for trk in tracks {
        out.extend_from_slice(b"MTrk");
        out.extend_from_slice(&(trk.len() as u32).to_be_bytes());
        out.extend_from_slice(trk);
    }
    out
}

fn push_track_name(trk: &mut Vec<u8>, name: &str) {
    push_vlq(trk, 0);
    trk.extend_from_slice(&[0xFF, 0x03]);
    push_vlq(trk, name.len() as u32);
    trk.extend_from_slice(name.as_bytes());
}

fn push_tempo_meta(trk: &mut Vec<u8>, delta: u32, bpm: f64) {
    let us = ((60_000_000.0 / bpm).round() as u32).clamp(1, 0x00FF_FFFF);
    let be = us.to_be_bytes();
    push_vlq(trk, delta);
    trk.extend_from_slice(&[0xFF, 0x51, 0x03, be[1], be[2], be[3]]);
}

fn push_end_of_track(trk: &mut Vec<u8>, delta: u32) {
    push_vlq(trk, delta);
    trk.extend_from_slice(&[0xFF, 0x2F, 0x00]);
}

/// Extracts every XML element `Id="<N>"` attribute (excluding `NoteId="..."`, `LomId`, etc.).
fn extract_all_xml_element_ids(xml: &str) -> Vec<(String, usize)> {
    let mut ids = Vec::new();
    let bytes = xml.as_bytes();
    let mut pos = 0usize;
    while let Some(rel) = xml[pos..].find(" Id=\"") {
        let attr_start = pos + rel;
        let val_start = attr_start + 5;
        if let Some(end_rel) = xml[val_start..].find('"') {
            let raw_val = &xml[val_start..val_start + end_rel];
            let parsed = raw_val
                .parse::<usize>()
                .unwrap_or_else(|e| panic!("Non-integer XML Id=\"{raw_val}\": {e}"));
            // Locate enclosing `<TagName` for clear failure diagnostics.
            let mut tag_start = attr_start;
            while tag_start > 0 && bytes[tag_start] != b'<' {
                tag_start -= 1;
            }
            let tag_name: String = xml[tag_start + 1..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            ids.push((tag_name, parsed));
            pos = val_start + end_rel + 1;
        } else {
            break;
        }
    }
    ids
}

fn extract_next_pointee_id(xml: &str) -> usize {
    let marker = "<NextPointeeId Value=\"";
    let start = xml.find(marker).expect("missing <NextPointeeId>") + marker.len();
    let end = xml[start..].find('"').expect("unterminated NextPointeeId") + start;
    xml[start..end]
        .parse::<usize>()
        .expect("integer NextPointeeId")
}

fn assert_strict_xml_balance_and_pointee_integrity(xml: &str) {
    assert!(
        !xml.contains("<ParameterName"),
        "Live 12 .als <EnvelopeTarget> must not emit non-schema <ParameterName>"
    );
    let mut stack: Vec<String> = Vec::new();
    let mut chain_targets: Vec<BTreeSet<usize>> = Vec::new();
    let mut chain_pointees: Vec<Vec<usize>> = Vec::new();
    let mut total_pointees = 0_usize;
    let mut total_targets = 0_usize;
    let bytes = xml.as_bytes();
    let mut i = 0_usize;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        if xml[i..].starts_with("<?") {
            let end = xml[i + 2..].find("?>").expect("closed XML decl") + i + 4;
            i = end;
            continue;
        }
        if xml[i..].starts_with("<!--") {
            let end = xml[i + 4..].find("-->").expect("closed XML comment") + i + 7;
            i = end;
            continue;
        }
        let mut j = i + 1;
        let mut in_quote = false;
        while j < bytes.len() {
            if bytes[j] == b'"' {
                in_quote = !in_quote;
            } else if bytes[j] == b'>' && !in_quote {
                break;
            }
            j += 1;
        }
        assert!(j < bytes.len(), "Unclosed `<` tag at byte {i}");
        let inner = xml[i + 1..j].trim();
        let is_closing = inner.starts_with('/');
        let is_self_closing = !is_closing && inner.ends_with('/');
        let body = if is_closing {
            inner[1..].trim()
        } else if is_self_closing {
            inner[..inner.len() - 1].trim()
        } else {
            inner
        };
        let tag_name: String = body
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == ':' || *c == '-')
            .collect();
        assert!(!tag_name.is_empty(), "Empty XML tag at byte {i}");

        let extract_uint_attr = |attr: &str| -> Option<usize> {
            let needle = format!("{attr}=\"");
            let pos = body.find(&needle)?;
            let tail = &body[pos + needle.len()..];
            let end = tail.find('"')?;
            Some(tail[..end].parse::<usize>().expect("integer XML attr"))
        };

        if is_closing {
            let opened = stack
                .pop()
                .unwrap_or_else(|| panic!("Unexpected closing </{tag_name}> at byte {i}"));
            assert_eq!(
                opened, tag_name,
                "Mismatched closing tag </{tag_name}> for <{opened}> at byte {i}"
            );
            if tag_name == "DeviceChain" {
                let targets = chain_targets.pop().expect("chain_targets");
                let pointees = chain_pointees.pop().expect("chain_pointees");
                if chain_targets.is_empty() {
                    for pid in pointees {
                        assert!(
                            targets.contains(&pid),
                            "<EnvelopeTarget><PointeeId Value=\"{pid}\"/> has no matching <AutomationTarget Id=\"{pid}\"> in the same track/master <DeviceChain>! Available: {targets:?}"
                        );
                    }
                }
            }
        } else {
            if tag_name == "DeviceChain" && !is_self_closing {
                chain_targets.push(BTreeSet::new());
                chain_pointees.push(Vec::new());
            } else if tag_name == "AutomationTarget" {
                let tid =
                    extract_uint_attr("Id").expect("<AutomationTarget> must carry integer Id");
                total_targets += 1;
                if let Some(root_chain) = chain_targets.first_mut() {
                    root_chain.insert(tid);
                }
            } else if tag_name == "PointeeId" {
                let pid = extract_uint_attr("Value").expect("<PointeeId> must carry integer Value");
                total_pointees += 1;
                if let Some(cur_chain) = chain_pointees.last_mut() {
                    cur_chain.push(pid);
                }
            }
            if !is_self_closing {
                stack.push(tag_name);
            }
        }
        i = j + 1;
    }
    assert!(stack.is_empty(), "Unclosed XML elements at EOF: {stack:?}");
    assert!(
        total_pointees >= 5 && total_targets >= 12,
        "Expected >= 5 bound <PointeeId> envelopes and >= 12 <AutomationTarget>s, got pointees={total_pointees}, targets={total_targets}"
    );
}

#[test]
fn m40_4_als12_strictly_unique_ids_full_schema_clips_samplerefs_devices_and_automation() {
    let mut ws = TonaWorkspace::new_starter("Live 12 Schema Test", 128.0);
    ws.master_source = String::from(
        "bpm: 128\n\
         meter: 4/4\n\
         root: C3\n\
         scale: #minor\n\n\
         space_verb = Reverb(room: 0.85, decay: 2.4s, mix: 1)\n\
         space_verb -> out\n\
         master_limiter = Limiter(ceiling: -1.0, release: 50ms)\n\
         master_limiter -> out\n\n\
         #verse 4bars { }\n\
         #chorus 4bars { }\n\n\
         song {\n\
             #verse\n\
             #chorus\n\
             vox 1 \"audio/vox_verse.wav\" dur: 4bars from: 1beat pitch: +2semitones warp: #complex_pro\n\
             vox 5 \"audio/vox_chorus.wav\" dur: 4bars reverse warp: #complex\n\
             lead.cutoff 1: 600hz  5: 2.8khz #exp\n\
             lead.volume 1: -4db  5: 0db\n\
             lead.pan 1: -0.25  5: 0.25\n\
             lead.send_space_verb 1: 0.15  5: 0.65\n\
             bpm 1: 128 #step  5: 132 #step\n\
         }\n",
    );
    ws.upsert_track_with_path(
        "lead",
        "Lead Synth",
        "#00E5FF",
        "tracks/lead.tona",
        "lead = PolySynth(waveform: #saw, cutoff: 1800hz, res: 0.35).delay(feedback: 0.4, mix: 0.3).reverb(room: 0.75, mix: 0.25)\n\n\
         mix {\n    lead -2db pan: -0.20 space_verb: -6db\n}\n\n\
         #verse {\n    lead [C4:4 E4:4 G4:4 B4:4 | C4:4 E4:4 G4:4 B4:4 | C4:4 E4:4 G4:4 B4:4 | C4:4 E4:4 G4:4 B4:4]\n}\n\n\
         #chorus {\n    lead [F4:4 A4:4 C5:4 E5:4 | F4:4 A4:4 C5:4 E5:4 | F4:4 A4:4 C5:4 E5:4 | F4:4 A4:4 C5:4 E5:4]\n}\n",
    );
    ws.upsert_track_with_path(
        "drums",
        "Drums",
        "#F43F5E",
        "tracks/drums.tona",
        "drums = Drum(#kick)\n\nmix {\n    drums 0db\n}\n\n\
         #verse {\n    drums [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n}\n\n\
         #chorus {\n    drums [X _ x _  X _ x _  X _ x _  X _ X _]\n}\n",
    );
    ws.upsert_track_with_path(
        "keys",
        "FM Keys",
        "#A855F7",
        "tracks/keys.tona",
        "keys = Fm(cutoff: 2200hz).compress(thresh: -18db, ratio: 4.0)\n\nmix {\n    keys -4db\n}\n\n\
         #chorus {\n    keys [<C4 Eb4 G4>:8 <F4 Ab4 C5>:8]\n}\n",
    );
    ws.upsert_track_with_path(
        "vox",
        "Lead Vocal",
        "#10B981",
        "tracks/vox.tona",
        "vox = Audio(warp: #complex_pro)\n\nmix {\n    vox -1db\n}\n",
    );

    let als_bytes = export_workspace_to_ableton_als_bytes(&ws);
    assert_eq!(&als_bytes[..2], &[0x1F, 0x8B]);
    let xml = decompress_ableton_als_bytes(&als_bytes).expect("decompress .als gzip");

    // 1. Strictly unique monotonic Id attributes across the ENTIRE XML document.
    let all_ids = extract_all_xml_element_ids(&xml);
    assert!(
        all_ids.len() >= 30,
        "Expected rich Live 12 schema with >= 30 Id-bearing elements, got {}",
        all_ids.len()
    );
    let mut seen = BTreeSet::new();
    let mut max_id = 0usize;
    for (tag, id) in &all_ids {
        assert!(
            seen.insert(*id),
            "Duplicate XML Id=\"{id}\" on <{tag}> in exported Live 12 .als!\nAll IDs: {all_ids:?}"
        );
        max_id = max_id.max(*id);
    }
    let next_pointee = extract_next_pointee_id(&xml);
    assert!(
        next_pointee > max_id,
        "NextPointeeId ({next_pointee}) must exceed max element Id ({max_id})"
    );

    // 2. Complete Live 12 schema structure + positioned clips + SampleRef + WarpMarkers + Devices + Automation.
    for required in [
        "<Ableton MajorVersion=\"5\" MinorVersion=\"12.0_",
        "<LiveSet>",
        "<Tracks>",
        "<MidiTrack Id=\"0\">",
        "<MidiTrack Id=\"1\">",
        "<MidiTrack Id=\"2\">",
        "<AudioTrack Id=\"3\">",
        "<ReturnTrack Id=\"",
        "<MasterTrack>",
        "<PreHearTrack>",
        "<SendsPre>",
        "<SendPreBool Id=\"",
        "<Scenes>",
        "<Scene Id=\"",
        "<TrackSendHolder Id=\"",
        "<CurrentStart Value=\"0.000\" />",
        "<CurrentEnd Value=\"16.000\" />",
        "<CurrentStart Value=\"16.000\" />",
        "<CurrentEnd Value=\"32.000\" />",
        "<RelativePath Value=\"audio/vox_verse.wav\" />",
        "<Name Value=\"vox_verse.wav\" />",
        "<RelativePath Value=\"audio/vox_chorus.wav\" />",
        "<Name Value=\"vox_chorus.wav\" />",
        "<PitchCoarse Value=\"2\" />",
        "<WarpMode Value=\"6\" />",
        "<WarpMode Value=\"4\" />",
        "<Reverse Value=\"true\" />",
        "<WarpMarkers>",
        "<WarpMarker Id=\"",
        "<UltraAnalog Id=\"",
        "<Delay Id=\"",
        "<Reverb Id=\"",
        "<DrumGroupDevice Id=\"",
        "<Operator Id=\"",
        "<Compressor2 Id=\"",
        "<Limiter Id=\"",
        "<AutomationEnvelopes>",
        "<AutomationEnvelope Id=\"",
        "<EnvelopeTarget>",
        "<PointeeId Value=\"",
        "<LockEnvelope Value=\"0\" />",
        "<FloatEvent Id=\"",
        "Time=\"0.000\" Value=\"600.0000\"",
        "Time=\"16.000\" Value=\"2800.0000\"",
        "Time=\"16.000\" Value=\"132.0000\"",
    ] {
        assert!(
            xml.contains(required),
            "Missing required Live 12 schema fragment '{required}' in:\n{xml}"
        );
    }
    assert_strict_xml_balance_and_pointee_integrity(&xml);

    // 3. Round-trip import back into Tona preserves BPM, multi-bar arrangement, and compiles cleanly.
    let roundtrip_vs =
        parse_ableton_als_to_source(None, Some(als_bytes)).expect("round-trip parse .als");
    assert!(roundtrip_vs.contains("bpm: 128"));
    let rt_compiled = compile(&roundtrip_vs);
    let rt_errors: Vec<_> = rt_compiled
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        rt_errors.is_empty(),
        "Round-trip .als -> .tona must compile with 0 errors, got {rt_errors:?}\n{roundtrip_vs}"
    );
}

fn build_expressive_multitrack_smf() -> Vec<u8> {
    // 480 PPQN, 3/4 meter (3 beats/bar = 1440 ticks/bar), D major (sf=+2, mi=0),
    // Tempo: 120 BPM @ tick 0 -> 144 BPM @ tick 2880 (bar 3 in 3/4).
    let mut trk0 = Vec::new();
    push_vlq(&mut trk0, 0);
    trk0.extend_from_slice(&[0xFF, 0x58, 0x04, 0x03, 0x02, 0x18, 0x08]); // 3/4
    push_vlq(&mut trk0, 0);
    trk0.extend_from_slice(&[0xFF, 0x59, 0x02, 0x02, 0x00]); // D major (+2 sharps, major)
    push_tempo_meta(&mut trk0, 0, 120.0);
    push_tempo_meta(&mut trk0, 2_880, 144.0); // Bar 3 in 3/4
    push_end_of_track(&mut trk0, 0);

    // Track 1: `piano` — CC64 sustain stretches short NoteOn (120 ticks) to full 3-beat bar (1440 ticks),
    // plus Pitch-Bend (+1.5 st at beat 1) & CC1 Mod Wheel (0.75 at beat 2), plus bar 4 note (multi-bar!).
    let mut trk_piano = Vec::new();
    push_track_name(&mut trk_piano, "piano");
    push_vlq(&mut trk_piano, 0);
    trk_piano.extend_from_slice(&[0xB0, 64, 127]); // Sustain ON @ 0
    push_vlq(&mut trk_piano, 0);
    trk_piano.extend_from_slice(&[0xE0, 0x00, 0x40]); // Pitch bend center (8192 = 0 st)
    push_vlq(&mut trk_piano, 0);
    trk_piano.extend_from_slice(&[0xB0, 1, 0]); // CC1 mod = 0
    push_vlq(&mut trk_piano, 0);
    trk_piano.extend_from_slice(&[0x90, 62, 108]); // D4 NoteOn @ 0
    push_vlq(&mut trk_piano, 120);
    trk_piano.extend_from_slice(&[0x80, 62, 64]); // Finger releases @ 0.25b, pedal still down!
    push_vlq(&mut trk_piano, 360); // abs = 480 (beat 1 = bar 1.2)
    let bend_plus_1_5: u16 = 8_192 + 6_144; // +1.5 st
    trk_piano.extend_from_slice(&[
        0xE0,
        (bend_plus_1_5 & 0x7F) as u8,
        ((bend_plus_1_5 >> 7) & 0x7F) as u8,
    ]);
    push_vlq(&mut trk_piano, 480); // abs = 960 (beat 2 = bar 1.3)
    trk_piano.extend_from_slice(&[0xB0, 1, 96]); // CC1 mod ~= 0.756
    push_vlq(&mut trk_piano, 480); // abs = 1440 (beat 3 = bar 2.1)
    trk_piano.extend_from_slice(&[0xB0, 64, 0]); // Sustain OFF -> D4 sustains full 3.0 beats (12 steps)!
    push_vlq(&mut trk_piano, 0);
    trk_piano.extend_from_slice(&[0xE0, 0x00, 0x40]); // Pitch bend back to 0
    push_vlq(&mut trk_piano, 2_880); // abs = 4320 (bar 4.1 in 3/4 -> 4-bar section!)
    trk_piano.extend_from_slice(&[0x90, 69, 100]); // A4 NoteOn @ bar 4
    push_vlq(&mut trk_piano, 960); // 2 beats
    trk_piano.extend_from_slice(&[0x80, 69, 64]);
    push_end_of_track(&mut trk_piano, 0);

    // Track 2: `kit` — GM Channel 10 (`0x99`/`0x89`) covering all 8 drum voice classes!
    let mut trk_drums = Vec::new();
    push_track_name(&mut trk_drums, "kit");
    let gm_hits: [u8; 8] = [36, 38, 42, 46, 39, 45, 51, 49];
    for (idx, note) in gm_hits.into_iter().enumerate() {
        push_vlq(&mut trk_drums, if idx == 0 { 0 } else { 120 });
        trk_drums.extend_from_slice(&[0x99, note, 112]);
        push_vlq(&mut trk_drums, 120);
        trk_drums.extend_from_slice(&[0x89, note, 64]);
    }
    push_end_of_track(&mut trk_drums, 0);

    // Track 3: `triplets` — exact 8th-note triplets (160 ticks = 1/3 beat @ 480 PPQN).
    let mut trk_trip = Vec::new();
    push_track_name(&mut trk_trip, "triplets");
    for (idx, pitch) in [62_u8, 66, 69, 74, 69, 66].into_iter().enumerate() {
        push_vlq(&mut trk_trip, if idx == 0 { 0 } else { 20 });
        trk_trip.extend_from_slice(&[0x91, pitch, 96]);
        push_vlq(&mut trk_trip, 140);
        trk_trip.extend_from_slice(&[0x81, pitch, 64]);
    }
    push_end_of_track(&mut trk_trip, 0);

    // Track 4: `grooved` — fractional beat micro-timing offset (+24 ticks = +0.05 beats on note 2).
    let mut trk_groove = Vec::new();
    push_track_name(&mut trk_groove, "grooved");
    push_vlq(&mut trk_groove, 0);
    trk_groove.extend_from_slice(&[0x92, 50, 100]); // D3 @ 0.0
    push_vlq(&mut trk_groove, 240);
    trk_groove.extend_from_slice(&[0x82, 50, 64]);
    push_vlq(&mut trk_groove, 264); // abs = 504 ticks = 1.05 beats (+0.05 beat nudge!)
    trk_groove.extend_from_slice(&[0x92, 57, 100]); // A3 @ 1.05
    push_vlq(&mut trk_groove, 240);
    trk_groove.extend_from_slice(&[0x82, 57, 64]);
    push_end_of_track(&mut trk_groove, 0);

    build_smf_type1(480, &[trk0, trk_piano, trk_drums, trk_trip, trk_groove])
}

#[test]
fn m40_4_midi_smf_import_preserves_meter_key_tempo_sustain_bend_cc1_gm_drums_and_triplets() {
    let smf = build_expressive_multitrack_smf();

    let ws = import_midi_smf_to_workspace(&smf).expect("import expressive SMF workspace");
    assert_eq!(ws.manifest.metadata.time_signature, (3, 4));
    assert_eq!(ws.manifest.metadata.root_key, "D3");
    assert_eq!(ws.manifest.metadata.scale, "major");
    assert!((ws.manifest.metadata.bpm - 120.0).abs() < 0.05);

    let full_src = import_midi_smf_to_source(&smf).expect("import expressive SMF source");
    assert_eq!(
        format_script(&full_src),
        full_src,
        "Imported MIDI source must be canonically formatted"
    );

    // Meter, key, tempo map, multi-bar section, GM drum voices, triplet grid, nudge, and CC curves.
    for expected in [
        "bpm: 120",
        "meter: 3/4",
        "root: D3",
        "scale: #major",
        "#main 4bars",
        "Drum(#kick)",
        "Drum(#snare)",
        "Drum(#hat_closed)",
        "Drum(#hat_open)",
        "Drum(#clap)",
        "Drum(#tom)",
        "Drum(#ride)",
        "Drum(#crash)",
        "]/8t",
        "nudge: 0.05",
        "1: 120 #step",
        "3: 144 #step",
        "piano.mpe_bend",
        "1.2: 1.5",
        "piano.vibrato_depth",
        "1.3: 0.756",
    ] {
        assert!(
            full_src.contains(expected),
            "Expected imported MIDI Tona to contain '{expected}', got:\n{full_src}"
        );
    }

    // Must compile with ZERO errors AND schedule exact CC64-sustained duration, triplets, & nudge!
    let compiled = compile(&full_src);
    let errors: Vec<_> = compiled
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        errors.is_empty(),
        "Expressive MIDI import must compile with 0 errors, got {errors:?}\nSource:\n{full_src}"
    );
    let graph = compiled.graph.expect("compiled graph");

    // Verify CC64 extended D4 from 1 step (0.225b gated) to full 12 steps (3.0b * 0.9 gate = 2.7b).
    let piano_first_dur = graph
        .events
        .iter()
        .find(|e| e.target_id == "piano" && e.event_type == EVENT_NOTE_ON && e.time_in_beats < 0.1)
        .and_then(|e| e.params.get(PARAM_DURATION_BEATS))
        .and_then(serde_json::Value::as_f64)
        .expect("piano D4 duration_beats");
    assert!(
        (2.65..=3.05).contains(&piano_first_dur),
        "CC64 sustain pedal must extend D4 from 0.25b to full 3-beat bar (2.7..=3.0b), got {piano_first_dur}"
    );

    // Verify 1/8T triplet timing (second onset at exact 1/3 beat).
    let mut triplet_onsets: Vec<f64> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "triplets" && e.event_type == EVENT_NOTE_ON)
        .map(|e| e.time_in_beats)
        .collect();
    triplet_onsets.sort_by(f64::total_cmp);
    assert!(
        triplet_onsets.len() >= 3
            && (triplet_onsets[1] - (1.0 / 3.0)).abs() < 0.02
            && (triplet_onsets[2] - (2.0 / 3.0)).abs() < 0.02,
        "Expected 1/8T triplet onsets at 1/3 and 2/3 beats, got {triplet_onsets:?}"
    );

    // Verify fractional-beat nudge (+0.05b -> onset at 1.05 beats).
    let grooved_nudged = graph
        .events
        .iter()
        .filter(|e| e.target_id == "grooved" && e.event_type == EVENT_NOTE_ON)
        .map(|e| e.time_in_beats)
        .any(|t| (t - 1.05).abs() < 0.01);
    assert!(
        grooved_nudged,
        "Expected fractional-beat nudged note at 1.05 beats in grooved track"
    );

    // Verify automation events emitted for tempo, pitch_bend, and CC1 mod.
    let auto_count = graph
        .events
        .iter()
        .filter(|e| e.event_type == EVENT_AUTOMATE)
        .count();
    assert!(
        auto_count >= 3,
        "Expected automation curves for tempo + pitch_bend + mod, got {auto_count}"
    );

    // Also verify minor key signature decoding (G minor: sf = -2, mi = 1).
    let mut minor_trk0 = Vec::new();
    push_vlq(&mut minor_trk0, 0);
    minor_trk0.extend_from_slice(&[0xFF, 0x59, 0x02, (-2_i8) as u8, 0x01]);
    push_vlq(&mut minor_trk0, 0);
    minor_trk0.extend_from_slice(&[0x90, 55, 100]);
    push_vlq(&mut minor_trk0, 480);
    minor_trk0.extend_from_slice(&[0x80, 55, 64]);
    push_end_of_track(&mut minor_trk0, 0);
    let minor_src =
        import_midi_smf_to_source(&build_smf_type1(480, &[minor_trk0])).expect("G minor SMF");
    assert!(
        minor_src.contains("root: G3") && minor_src.contains("scale: #minor"),
        "Expected G3 #minor from FF 59 (-2, 1), got:\n{minor_src}"
    );
}

#[test]
fn m40_4_midi_append_non_destructively_preserves_existing_tracks_routing_and_ffi_mode() {
    let existing = "\
bpm: 126
root: C3
scale: #minor

kick = Drum(#kick)
lead = PolySynth(waveform: #saw, cutoff: 1.5khz).compress(thresh: -18db, ratio: 4)
kick -> lead.compress.sidechain

mix {
    kick -1db
    lead -3db pan: 0.2
}

#intro 2bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    lead [C4:4 Eb4:4 G4:4 Bb4:4]
}

#drop 2bars {
    kick [X _ x _  X _ x _  X _ x _  X _ X _]
    lead [F4:4 Ab4:4 C5:4 Eb5:4]
}

song {
    #intro
    #drop
}
";

    // Build a 2-track SMF whose track names deliberately collide with `lead` and `kick`!
    let mut trk0 = Vec::new();
    push_tempo_meta(&mut trk0, 0, 126.0);
    push_tempo_meta(&mut trk0, 3_840, 134.0); // mid-song tempo change @ bar 3
    push_end_of_track(&mut trk0, 0);

    let mut trk_lead = Vec::new();
    push_track_name(&mut trk_lead, "lead");
    push_vlq(&mut trk_lead, 0);
    trk_lead.extend_from_slice(&[0x90, 72, 105]); // C5
    push_vlq(&mut trk_lead, 960);
    trk_lead.extend_from_slice(&[0x80, 72, 64]);
    push_vlq(&mut trk_lead, 0);
    trk_lead.extend_from_slice(&[0x90, 75, 98]); // Eb5
    push_vlq(&mut trk_lead, 960);
    trk_lead.extend_from_slice(&[0x80, 75, 64]);
    push_end_of_track(&mut trk_lead, 0);

    let mut trk_drums = Vec::new();
    push_track_name(&mut trk_drums, "kick");
    push_vlq(&mut trk_drums, 0);
    trk_drums.extend_from_slice(&[0x99, 36, 118]); // kick
    push_vlq(&mut trk_drums, 480);
    trk_drums.extend_from_slice(&[0x89, 36, 64]);
    push_vlq(&mut trk_drums, 0);
    trk_drums.extend_from_slice(&[0x99, 38, 112]); // snare
    push_vlq(&mut trk_drums, 480);
    trk_drums.extend_from_slice(&[0x89, 38, 64]);
    push_end_of_track(&mut trk_drums, 0);

    let smf = build_smf_type1(480, &[trk0, trk_lead, trk_drums]);
    let appended = append_midi_smf_to_source(existing, &smf).expect("append MIDI to source");
    assert_eq!(
        format_script(&appended),
        appended,
        "Appended source must match format_script output"
    );

    // Every existing track, sidechain pipe, mix balance, and arrangement row is intact,
    // while imported tracks are cleanly uniquified and placed in song {}.
    for must_keep in [
        "kick = Drum(#kick)",
        "lead = PolySynth(waveform: #saw, cutoff: 1.5khz)",
        "kick -> lead.compress.sidechain",
        "lead_2",
        "PolySynth(waveform: #saw)",
        "kick_2_kick",
        "kick_2_snare",
        "= Drum(#snare)",
        "#intro 2bars",
        "#drop 2bars",
        "#midi_import",
        "#midi_import",
        "3: 134 #step",
    ] {
        assert!(
            appended.contains(must_keep),
            "Non-destructive MIDI append missing '{must_keep}' in:\n{appended}"
        );
    }

    let compiled = compile(&appended);
    let errs: Vec<_> = compiled
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        errs.is_empty(),
        "Appended MIDI project must compile with 0 errors, got {errs:?}\n{appended}"
    );

    // Exercise live FFI ImportMidiBytes in append mode vs replace mode.
    let tmp = tempfile::tempdir().expect("tempdir");
    let studio = TonaNativeStudioInstance::new(48_000.0, tmp.path().to_path_buf())
        .expect("create FFI studio");
    let loaded_init = studio.execute_command(StudioBridgeRequest::LoadScript {
        code: String::from(existing),
        quantized: false,
    });
    assert!(matches!(
        loaded_init,
        StudioBridgeResponse::DocumentUpdated { .. }
    ));
    let append_resp = studio.execute_command(StudioBridgeRequest::ImportMidiBytes {
        midi_bytes: smf,
        append: Some(true),
        mode: Some(String::from("append")),
    });
    let StudioBridgeResponse::DocumentUpdated { code, .. } = append_resp else {
        panic!("Expected DocumentUpdated from FFI MIDI append, got {append_resp:?}");
    };
    assert!(code.contains("kick -> lead.compress.sidechain"));
    assert!(code.contains("lead_2") && code.contains("kick_2_snare"));
    assert!(code.contains("Drum(#snare)"));

    // Cross-meter append (3/4 SMF with FF 51 tempo @ tick 2880 = beat 6.0 into 4/4 host) must
    // place the mid-song tempo change at host 4/4 bar 2 beat 3 (`2.3: 144 #step`, NOT `3:`) and
    // preserve cross-bar CC64 sustained note durations even when another note follows in a later bar!
    let mut trk_meta_34 = Vec::new();
    push_vlq(&mut trk_meta_34, 0);
    trk_meta_34.extend_from_slice(&[0xFF, 0x58, 0x04, 0x03, 0x02, 0x18, 0x08]); // 3/4
    push_tempo_meta(&mut trk_meta_34, 0, 120.0);
    push_tempo_meta(&mut trk_meta_34, 2_880, 144.0); // beat 6.0 = 2.3 in host 4/4
    push_end_of_track(&mut trk_meta_34, 0);

    let mut trk_crossbar = Vec::new();
    push_track_name(&mut trk_crossbar, "rhodes");
    push_vlq(&mut trk_crossbar, 960); // beat 2.0 (step 8)
    trk_crossbar.extend_from_slice(&[0xB0, 64, 127]); // CC64 sustain ON
    push_vlq(&mut trk_crossbar, 0);
    trk_crossbar.extend_from_slice(&[0x90, 64, 104]); // E4 NoteOn @ step 8
    push_vlq(&mut trk_crossbar, 120); // finger lifts @ beat 2.25
    trk_crossbar.extend_from_slice(&[0x80, 64, 64]);
    push_vlq(&mut trk_crossbar, 1_320); // abs = 2400 = beat 5.0 (step 20, crosses 4/4 barline @ 16!)
    trk_crossbar.extend_from_slice(&[0xB0, 64, 0]); // CC64 sustain OFF -> E4:12 across barline!
    push_vlq(&mut trk_crossbar, 480); // abs = 2880 = beat 6.0 (step 24, later note in bar 2!)
    trk_crossbar.extend_from_slice(&[0x90, 67, 100]); // G4 NoteOn @ step 24
    push_vlq(&mut trk_crossbar, 480);
    trk_crossbar.extend_from_slice(&[0x80, 67, 64]);
    push_end_of_track(&mut trk_crossbar, 0);

    let smf_34 = build_smf_type1(480, &[trk_meta_34, trk_crossbar]);
    let appended_cross =
        append_midi_smf_to_source(existing, &smf_34).expect("cross-meter + cross-bar CC64 append");
    assert!(
        appended_cross.contains("2.3: 144 #step") && !appended_cross.contains(" 3: 144"),
        "Appending 3/4 SMF beat-6.0 tempo into 4/4 host must emit `2.3: 144 #step`:\n{appended_cross}"
    );
    assert!(
        appended_cross.contains("E4:12@"),
        "Cross-bar CC64 sustain before later bar-2 note must preserve full E4:12 duration:\n{appended_cross}"
    );
    let cross_errs: Vec<_> = compile(&appended_cross)
        .diagnostics
        .into_iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        cross_errs.is_empty(),
        "Cross-meter + cross-bar CC64 appended script must compile cleanly: {cross_errs:?}\n{appended_cross}"
    );
}

#[test]
fn m40_4_unclipped_over_120s_video_duration_script_shader_and_exact_multisecond_gif() {
    // 1. 80-bar song at 120 BPM = 320 beats = 160.0s (> 120.0s — zero hardcoded 120s cap!).
    let long_song = "\
bpm: 120
lead = PolySynth(waveform: #saw, cutoff: 1.6khz)
#part_a 40bars {
    lead [C4:4 E4:4 G4:4 B4:4]
}
#part_b 40bars {
    lead [F4:4 A4:4 C5:4 E5:4]
}
song {
    #part_a
    #part_b
}
";
    let long_graph = compile(long_song).graph.expect("compile 80-bar song");
    let full_dur = compute_full_song_video_duration_seconds(long_song, &long_graph);
    assert!(
        (full_dur - 160.0).abs() < 0.25,
        "Full-song video duration must NOT clamp at 120s; expected 160.0s, got {full_dur}s"
    );

    // 2. Multi-second animated GIF via FFI (2.5s @ 12 FPS = 30 frames > old 24-frame cap):
    //    exact frame_count == round(2.5 * 12) == 30 and exact summed GCE delays == 250 cs (2.50s).
    let tmp = tempfile::tempdir().expect("tempdir");
    let studio = TonaNativeStudioInstance::new(44_100.0, tmp.path().to_path_buf())
        .expect("create FFI studio");
    let script_a = "\
bpm: 128
kick = Drum(#kick, gain: 0.85)
lead = PolySynth(waveform: #saw, cutoff: 2.2khz, gain: 0.6)
viz = VideoOut(scene: #neon_tunnel, bloom: 1.5, kaleidoscope: 6)
kick -> viz
kick -> out
lead -> out
#main 2bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    lead [C4 Eb4 G4 C5  _ _ _ _  F3 Ab3 C4 F4  _ _ _ _]
}
song {
    #main
}
";
    let loaded_a = studio.execute_command(StudioBridgeRequest::LoadScript {
        code: String::from(script_a),
        quantized: false,
    });
    assert!(matches!(
        loaded_a,
        StudioBridgeResponse::DocumentUpdated { .. }
    ));

    let gif_resp_a = studio.execute_command(StudioBridgeRequest::ExportVideo {
        format: Some(String::from("gif")),
        width: Some(96),
        height: Some(54),
        fps: Some(12.0),
        preset: None, // Must honor the script's own VideoOut(scene: #neon_tunnel)!
        duration_seconds: Some(2.5),
        start_beat: None,
        end_beat: None,
        section_name: None,
    });
    let StudioBridgeResponse::VideoExported {
        video_bytes: gif_a,
        frame_count,
        duration_seconds,
        width,
        height,
        ..
    } = gif_resp_a
    else {
        panic!("Expected VideoExported GIF, got {gif_resp_a:?}");
    };
    assert_eq!((width, height), (96, 54));
    assert_eq!(
        frame_count, 30,
        "Expected exact round(2.5 * 12) = 30 frames, got {frame_count}"
    );
    assert!((duration_seconds - 2.5).abs() < 0.05);

    let timing = inspect_gif89a_bytes(&gif_a).expect("valid GIF89a binary");
    assert_eq!((timing.width, timing.height), (96, 54));
    assert!(timing.has_loop_extension);
    assert_eq!(timing.frame_count, 30);
    assert!(
        timing.distinct_frame_hashes >= 6,
        "Multi-second audio-reactive GIF must have genuine frame-to-frame visual variation, got {} distinct frames",
        timing.distinct_frame_hashes
    );
    let delay_err = (timing.total_duration_seconds() - 2.5).abs();
    assert!(
        delay_err <= (1.0 / 12.0),
        "Summed GIF GCE delays ({:.2}s) must match 2.50s within 1 frame, err={delay_err:.3}s",
        timing.total_duration_seconds()
    );

    // 3. Changing the script's VideoOut preset & parameters must deterministically change output!
    let script_b = script_a.replace(
        "scene: #neon_tunnel, bloom: 1.5, kaleidoscope: 6",
        "scene: #solar_eclipse, bloom: 0.15, kaleidoscope: 1",
    );
    let loaded_b = studio.execute_command(StudioBridgeRequest::LoadScript {
        code: script_b,
        quantized: false,
    });
    assert!(matches!(
        loaded_b,
        StudioBridgeResponse::DocumentUpdated { .. }
    ));
    let gif_resp_b = studio.execute_command(StudioBridgeRequest::ExportVideo {
        format: Some(String::from("gif")),
        width: Some(96),
        height: Some(54),
        fps: Some(12.0),
        preset: None,
        duration_seconds: Some(2.5),
        start_beat: None,
        end_beat: None,
        section_name: None,
    });
    let StudioBridgeResponse::VideoExported {
        video_bytes: gif_b, ..
    } = gif_resp_b
    else {
        panic!("Expected VideoExported GIF B");
    };
    assert_ne!(
        gif_a, gif_b,
        "Exported GIF must reflect the user's actual .tona VideoOut preset and shader parameters"
    );

    // 4. Scoped loop `[4.0, 6.0)` vs `[0.0, 2.0)` on an asymmetric silent-intro / loud-drop song:
    //    both render exact 1.0s @ 10 FPS = 10 frames (at 120 BPM) AND start at `start_beat` (NOT 0.0)!
    let scoped_song = "\
bpm: 120
kick = Drum(#kick, gain: 0.9)
lead = PolySynth(waveform: #saw, cutoff: 2.4khz, gain: 0.7)
viz = VideoOut(scene: #cyberpunk_spectrum, bloom: 1.4, reactivity: 2.0)
kick -> viz
kick -> out
lead -> out
#quiet_intro 1bar {
    lead [_ _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]
}
#loud_drop 1bar {
    kick [X X X X  X X X X  X X X X  X X X X]
    lead [C4 E4 G4 C5  C4 E4 G4 C5  C4 E4 G4 C5  C4 E4 G4 C5]
}
song {
    #quiet_intro
    #loud_drop
}
";
    let loaded_scoped = studio.execute_command(StudioBridgeRequest::LoadScript {
        code: String::from(scoped_song),
        quantized: false,
    });
    assert!(matches!(
        loaded_scoped,
        StudioBridgeResponse::DocumentUpdated { .. }
    ));
    let StudioBridgeResponse::VideoExported {
        video_bytes: intro_gif,
        frame_count: intro_fc,
        duration_seconds: intro_dur,
        ..
    } = studio.execute_command(StudioBridgeRequest::ExportVideo {
        format: Some(String::from("gif")),
        width: Some(64),
        height: Some(36),
        fps: Some(10.0),
        preset: None,
        duration_seconds: None,
        start_beat: Some(0.0),
        end_beat: Some(2.0),
        section_name: None,
    })
    else {
        panic!("Expected scoped intro GIF");
    };
    let StudioBridgeResponse::VideoExported {
        video_bytes: drop_loop_gif,
        frame_count: drop_fc,
        duration_seconds: drop_dur,
        ..
    } = studio.execute_command(StudioBridgeRequest::ExportVideo {
        format: Some(String::from("gif")),
        width: Some(64),
        height: Some(36),
        fps: Some(10.0),
        preset: None,
        duration_seconds: None,
        start_beat: Some(4.0),
        end_beat: Some(6.0),
        section_name: None,
    })
    else {
        panic!("Expected scoped drop-loop GIF");
    };
    let StudioBridgeResponse::VideoExported {
        frame_count: sec_fc,
        duration_seconds: sec_dur,
        ..
    } = studio.execute_command(StudioBridgeRequest::ExportVideo {
        format: Some(String::from("gif")),
        width: Some(64),
        height: Some(36),
        fps: Some(10.0),
        preset: None,
        duration_seconds: None,
        start_beat: None,
        end_beat: None,
        section_name: Some(String::from("#loud_drop")),
    })
    else {
        panic!("Expected section-scoped GIF");
    };
    assert_eq!((intro_fc, drop_fc, sec_fc), (10, 10, 20));
    assert!((intro_dur - 1.0).abs() < 0.05 && (drop_dur - 1.0).abs() < 0.05);
    assert!((sec_dur - 2.0).abs() < 0.05);
    assert_ne!(
        intro_gif, drop_loop_gif,
        "Scoped loop GIF at [4.0, 6.0) must start at beat 4.0 (#loud_drop), not beat 0.0!"
    );
}
