//! M40.6 verification suite: clean `PascalCase` autocomplete & diagnostics, context-scoped
//! completions, multi-channel `AudioInputRoute` extraction, and bidirectional native MIDI (`midir`) FFI.

use std::ffi::{CStr, CString};

use audio_engine::engine::input_capture::{
    AudioInputChannel, InputCaptureManager, InputMonitorMode,
};
use tonalang::{
    audio_engine_bridge::{
        AudioInputRoute, AudioInputRouteError, InputRouteExtractStatus, closest_module_name,
        validate_module_type,
    },
    completion::{
        get_all_completions, get_completions, get_completions_at, is_hidden_internal_symbol,
        sanitize_completion_doc,
    },
    lens::extract_document_lens,
};

#[test]
fn autocomplete_strips_raw_markdown_and_hides_frozen_track_and_internal_symbols() {
    let all = get_all_completions();
    assert!(
        !all.is_empty(),
        "global completion catalog must be populated"
    );

    for item in &all {
        let lower = item.label.to_ascii_lowercase();
        assert!(
            !lower.contains("frozentrack") && !lower.contains("frozen_track"),
            "FrozenTrack must never leak into user-facing completions: {:?}",
            item
        );
        assert!(
            !item.label.starts_with("__") && !item.label.starts_with("#__"),
            "Internal __* symbols must never leak into completions: {:?}",
            item
        );
        if let Some(detail) = item.detail.as_deref() {
            assert!(
                !detail.starts_with('#') && !detail.contains("# ") && !detail.contains("##"),
                "Raw markdown heading leaked into completion detail for '{}': {detail}",
                item.label
            );
            assert!(
                !detail.contains('`'),
                "Raw backtick leaked into completion detail for '{}': {detail}",
                item.label
            );
            assert!(
                !detail.contains("**"),
                "Raw bold markdown leaked into completion detail for '{}': {detail}",
                item.label
            );
        }
    }

    // Fuzzy/prefix search for FrozenTrack or __internal must yield zero internal items.
    for query in ["Frozen", "FrozenTrack", "frozen_track", "__"] {
        let hits = get_completions(query);
        assert!(
            hits.iter().all(|c| !is_hidden_internal_symbol(&c.label)),
            "Query '{query}' leaked hidden internal symbol: {hits:?}"
        );
    }

    // In-scope user source containing an internal `__freeze_tmp` binding hides it and strips backticks.
    let src = r#"__freeze_tmp = Saw()
lead = PolySynth()
"#;
    let rhs = get_completions_at(&format!("{src}pad = "), 3, 6);
    assert!(
        !rhs.iter()
            .any(|c| c.label.contains("Frozen") || c.label.starts_with("__")),
        "Assignment RHS leaked internal symbols: {rhs:?}"
    );
    let lead_item = rhs
        .iter()
        .find(|c| c.label == "lead")
        .expect("in-scope binding `lead` should be offered");
    assert!(
        !lead_item
            .detail
            .as_deref()
            .expect("in-scope binding detail present")
            .contains('`'),
        "Binding detail must not contain backticks: {lead_item:?}"
    );

    // Direct doc sanitizer checks links, fences, headings, bold, and backticks.
    let doc = sanitize_completion_doc(
        "# Reverb Module\n\nLush **stereo** `FDN` reverb with [damping](docs/reverb.md) (`ReverbNode`). Extra detail.",
    );
    assert_eq!(doc, "Lush stereo FDN reverb with damping.");
}

#[test]
fn diagnostics_emit_canonical_pascal_case_did_you_mean_hints() {
    assert_eq!(
        closest_module_name("BassSynt").as_deref(),
        Some("BassSynth")
    );
    assert_eq!(
        closest_module_name("basssynt").as_deref(),
        Some("BassSynth")
    );
    assert_eq!(closest_module_name("SubBas").as_deref(), Some("SubBass"));
    assert_eq!(
        closest_module_name("AnalogMon").as_deref(),
        Some("AnalogMono")
    );
    assert_eq!(
        closest_module_name("PolySynt").as_deref(),
        Some("PolySynth")
    );
    assert_eq!(closest_module_name("DrumMachin").as_deref(), Some("Drum"));
    assert_eq!(
        closest_module_name("GrandPian").as_deref(),
        Some("GrandPiano")
    );

    // Internal FrozenTrack is never suggested even for an exact 1-char typo.
    let frozen_hint = closest_module_name("FrozenTrac").expect("registry non-empty");
    assert_ne!(frozen_hint, "FrozenTrack");
    assert!(!frozen_hint.to_ascii_lowercase().contains("frozen"));
    assert!(
        frozen_hint.starts_with(|c: char| c.is_ascii_uppercase()),
        "Suggestion must be PascalCase, got '{frozen_hint}'"
    );

    // End-to-end Tona compile diagnostic verifies `BassSynth` (never lowercase `basssynth`).
    let diag = validate_module_type("BassSynt", 1, 8).expect("typo must emit diagnostic");
    assert!(
        diag.message.contains("did you mean 'BassSynth'?"),
        "Expected PascalCase 'BassSynth', got: {}",
        diag.message
    );
    assert!(
        !diag.message.contains("'basssynth'"),
        "Must never emit lowercase 'basssynth': {}",
        diag.message
    );

    let lens = extract_document_lens("bass = BassSynt()\n");
    let has_pascal_bass = lens
        .diagnostics
        .iter()
        .any(|d| d.message.contains("did you mean 'BassSynth'?"));
    assert!(
        has_pascal_bass,
        "Lens/evaluator diagnostics must suggest canonical PascalCase 'BassSynth': {:?}",
        lens.diagnostics
    );
}

#[test]
fn completions_are_cleanly_scoped_by_syntax_context() {
    // 1. Constructor context (`bass = Ba`) -> canonical PascalCase constructors only.
    let ctor_items = get_completions_at("bass = Ba", 1, 9);
    assert!(
        ctor_items.iter().any(|c| c.label == "BassSynth"),
        "Constructor context must offer BassSynth: {ctor_items:?}"
    );
    assert!(
        ctor_items.iter().all(|c| !c.label.starts_with('#')
            && !c.label.ends_with(':')
            && c.kind != "parameter"
            && c.kind != "port"),
        "Constructor context must not leak #tags, param:, or ports: {ctor_items:?}"
    );
    assert!(
        !ctor_items.iter().any(|c| c.label == "basssynth"),
        "Constructor context must not emit lowercase 'basssynth': {ctor_items:?}"
    );

    // 2. Method context (`lead.`) -> methods and modulatable params only (no constructors/#tags).
    let method_src = r#"lead = PolySynth()
lead."#;
    let method_items = get_completions_at(method_src, 2, 5);
    assert!(
        method_items.iter().any(|c| c.label == "reverb")
            && method_items.iter().any(|c| c.label == "lpf"),
        "Method context must offer chain FX methods: {method_items:?}"
    );
    assert!(
        method_items.iter().all(|c| {
            matches!(c.kind.as_str(), "method" | "parameter")
                && !c.label.starts_with('#')
                && !c.label.ends_with(':')
                && c.label != "frozen_track"
        }),
        "Method context leaked non-method items or frozen_track: {method_items:?}"
    );

    // 3. Parameter context (`lead = PolySynth(cutoff: 800hz, `) -> unused PolySynth params only.
    let param_src = "lead = PolySynth(cutoff: 800hz, ";
    let param_items = get_completions_at(param_src, 1, param_src.len());
    assert!(
        !param_items.is_empty(),
        "PolySynth call params must not be empty"
    );
    assert!(
        param_items
            .iter()
            .all(|c| c.kind == "parameter" && c.label.ends_with(':')),
        "Call arg-key position must return strictly `param:` items (not global keywords/modules): {param_items:?}"
    );
    assert!(
        !param_items.iter().any(|c| c.label == "cutoff:"),
        "Already-supplied `cutoff:` must be omitted: {param_items:?}"
    );
    assert!(
        param_items
            .iter()
            .any(|c| c.label == "resonance:" || c.label == "res:"),
        "Expected resonance:/res: in PolySynth call params: {param_items:?}"
    );

    // 4. `#tag` context (`scale: #`, `waveform: #`, `warp: #`) -> strictly scoped `#` tags.
    let scale_tags = get_completions_at("scale: #", 1, 8);
    assert!(
        scale_tags.iter().any(|c| c.label == "#minor")
            && scale_tags.iter().any(|c| c.label == "#dorian"),
        "scale: # must include #minor and #dorian: {scale_tags:?}"
    );
    assert!(
        scale_tags
            .iter()
            .all(|c| c.label.starts_with('#') && c.kind == "scale"),
        "scale: # must only offer scale tags: {scale_tags:?}"
    );

    let wave_tags = get_completions_at("lead = PolySynth(waveform: #", 1, 28);
    assert!(
        wave_tags.iter().any(|c| c.label == "#saw")
            && wave_tags
                .iter()
                .all(|c| c.label.starts_with('#') && c.kind == "waveform"),
        "waveform: # must only offer waveform tags: {wave_tags:?}"
    );

    let warp_tags = get_completions_at("vox = Audio(warp: #", 1, 19);
    assert!(
        warp_tags.iter().any(|c| c.label == "#complex_pro")
            && warp_tags.iter().any(|c| c.label == "#beats")
            && warp_tags.iter().all(|c| c.label.starts_with('#')),
        "warp: # must offer canonical warp mode tags: {warp_tags:?}"
    );
}

#[test]
fn multi_channel_audio_input_route_extracts_exact_physical_channels_safely() {
    // 8-channel interface enumerates Stereo 1/2..7/8 then Mono 1..8.
    let routes_8 = AudioInputRoute::enumerate_for_interface(8);
    let labels: Vec<String> = routes_8.iter().map(|r| r.display_label()).collect();
    assert_eq!(
        labels,
        vec![
            "Stereo 1/2",
            "Stereo 3/4",
            "Stereo 5/6",
            "Stereo 7/8",
            "Mono 1",
            "Mono 2",
            "Mono 3",
            "Mono 4",
            "Mono 5",
            "Mono 6",
            "Mono 7",
            "Mono 8",
        ]
    );

    // Strict parsing accepts canonical labels/specs and rejects invalid inputs loudly.
    assert_eq!(
        AudioInputRoute::parse("Stereo 3/4"),
        Ok(AudioInputRoute::Stereo {
            first: 3,
            second: 4
        })
    );
    assert_eq!(
        AudioInputRoute::parse("5/6"),
        Ok(AudioInputRoute::Stereo {
            first: 5,
            second: 6
        })
    );
    assert_eq!(
        AudioInputRoute::parse("Mono 2"),
        Ok(AudioInputRoute::Mono { channel: 2 })
    );
    assert_eq!(
        AudioInputRoute::parse("7"),
        Ok(AudioInputRoute::Mono { channel: 7 })
    );
    assert_eq!(
        AudioInputRoute::parse("0"),
        Err(AudioInputRouteError::ChannelZero)
    );
    assert_eq!(
        AudioInputRoute::parse("2/2"),
        Err(AudioInputRouteError::DuplicateStereoChannel { channel: 2 })
    );
    assert!(matches!(
        AudioInputRoute::parse("99"),
        Err(AudioInputRouteError::ChannelOutOfBounds { channel: 99, .. })
    ));
    assert!(AudioInputRoute::parse("").is_err());
    assert!(AudioInputRoute::parse("Mono 1/2").is_err());

    // Construct a 4-frame, 4-channel interleaved hardware buffer where each channel carries a
    // unique signature: ch1=0.11..0.14, ch2=-0.21..-0.24, ch3=0.31..0.34, ch4=-0.41..-0.44.
    let hw_interleaved: [f32; 16] = [
        0.11, -0.21, 0.31, -0.41, // frame 0
        0.12, -0.22, 0.32, -0.42, // frame 1
        0.13, -0.23, 0.33, -0.43, // frame 2
        0.14, -0.24, 0.34, -0.44, // frame 3
    ];

    // Mono 2 centers physical channel 2 on both L/R and captures 1-ch mono.
    let mono2 = AudioInputRoute::mono(2).expect("valid Mono 2");
    let mut left = [9.0f32; 4];
    let mut right = [9.0f32; 4];
    let rep = mono2.extract_stereo_bus(&hw_interleaved, 4, &mut left, &mut right);
    assert_eq!(rep.status, InputRouteExtractStatus::Ok);
    assert_eq!(rep.frames_extracted, 4);
    assert_eq!(left, [-0.21, -0.22, -0.23, -0.24]);
    assert_eq!(right, [-0.21, -0.22, -0.23, -0.24]);

    let mut mono_cap = [0.0f32; 4];
    let cap_rep = mono2.extract_capture_samples(&hw_interleaved, 4, &mut mono_cap);
    assert_eq!(cap_rep.samples_written, 4);
    assert_eq!(mono_cap, [-0.21, -0.22, -0.23, -0.24]);

    // Stereo 3/4 extracts ch3 -> Left, ch4 -> Right with zero bleed from ch1/ch2.
    let stereo34 = AudioInputRoute::stereo(3, 4).expect("valid Stereo 3/4");
    let rep34 = stereo34.extract_stereo_bus(&hw_interleaved, 4, &mut left, &mut right);
    assert_eq!(rep34.status, InputRouteExtractStatus::Ok);
    assert_eq!(left, [0.31, 0.32, 0.33, 0.34]);
    assert_eq!(right, [-0.41, -0.42, -0.43, -0.44]);

    // Out-of-range Stereo 5/6 on a 4-channel interface outputs pure silence (no panic, no ch1 leak).
    let stereo56 = AudioInputRoute::stereo(5, 6).expect("valid Stereo 5/6");
    let rep56 = stereo56.extract_stereo_bus(&hw_interleaved, 4, &mut left, &mut right);
    assert_eq!(
        rep56.status,
        InputRouteExtractStatus::ChannelUnavailable {
            requested_channel: 5,
            available_channels: 4,
        }
    );
    assert_eq!(left, [0.0; 4]);
    assert_eq!(right, [0.0; 4]);

    // InputCaptureManager demuxes Mono 2 and Stereo 3/4 concurrently into distinct WAV takes.
    let mut mgr = InputCaptureManager::new(48_000);
    mgr.arm_track(
        "vox_mono2",
        AudioInputChannel::try_parse("Mono 2").expect("parse Mono 2"),
        InputMonitorMode::Auto,
    );
    mgr.arm_track(
        "synth_34",
        AudioInputChannel::try_parse("Stereo 3/4").expect("parse Stereo 3/4"),
        InputMonitorMode::In,
    );
    mgr.start_recording(0.0);
    mgr.feed_hardware_interleaved_pcm(&hw_interleaved, 4);
    let takes = mgr.stop_recording(4.0, 120.0);
    assert_eq!(takes.len(), 2);
    let vox_take = takes
        .iter()
        .find(|t| t.track_id == "vox_mono2")
        .expect("vox_mono2 take");
    let synth_take = takes
        .iter()
        .find(|t| t.track_id == "synth_34")
        .expect("synth_34 take");
    assert_eq!(vox_take.channels, 1);
    assert_eq!(synth_take.channels, 2);
    assert!(vox_take.peak_dbfs > -20.0 && synth_take.peak_dbfs > -12.0);
    assert_ne!(vox_take.sha256_hex, synth_take.sha256_hex);
}

#[cfg(feature = "native-midi")]
#[test]
fn native_midi_manager_and_c_abi_ffi_stream_bidirectional_io_safely() {
    use tonalang::ffi_midi::{
        LoopbackPortPair, MIDI_FFI_ERR_INVALID_PACKET, MIDI_FFI_ERR_NULL_PTR,
        MIDI_FFI_ERR_PORT_NOT_FOUND, MidiPacketKind, MidiPortDirection, NativeMidiPollSnapshot,
        NativeMidiPortSnapshot, NativeMidiSubscribeReport, tona_midi_attach_loopback_json,
        tona_midi_create, tona_midi_destroy, tona_midi_drain_loopback_output_json,
        tona_midi_free_string, tona_midi_list_ports_json, tona_midi_poll_events_json,
        tona_midi_push_loopback_input, tona_midi_send_bytes, tona_midi_subscribe_inputs_json,
        tonband_enumerate_input_routes_json,
    };

    // SAFETY: `ptr` must have been allocated by a `tona_midi_*_json` C ABI function and not yet freed.
    unsafe fn take_c_string(ptr: *mut core::ffi::c_char) -> String {
        assert!(!ptr.is_null(), "expected non-null JSON C string");
        // SAFETY: Pointer came from a `tona_midi_*_json` FFI function and is freed immediately below.
        let text = unsafe { CStr::from_ptr(ptr) }
            .to_str()
            .expect("valid UTF-8")
            .to_owned();
        // SAFETY: Frees string allocated by `tona_midi_*_json`.
        unsafe { tona_midi_free_string(ptr) };
        text
    }

    // Null handle safety checks.
    // SAFETY: Explicitly testing null-handle rejection contract.
    unsafe {
        assert!(tona_midi_list_ports_json(core::ptr::null_mut()).is_null());
        assert_eq!(
            tona_midi_send_bytes(
                core::ptr::null_mut(),
                core::ptr::null(),
                [0x90, 60, 100].as_ptr(),
                3
            ),
            MIDI_FFI_ERR_NULL_PTR
        );
    }

    let handle = tona_midi_create();
    assert!(!handle.is_null());

    // 1. Real `midir` hardware enumeration & subscription succeeds cleanly even on 0-device hosts.
    // SAFETY: `handle` is live and valid until `tona_midi_destroy`.
    let initial_ports: NativeMidiPortSnapshot = unsafe {
        serde_json::from_str(&take_c_string(tona_midi_list_ports_json(handle)))
            .expect("parse port snapshot")
    };
    // SAFETY: `handle` is live.
    let sub_report: NativeMidiSubscribeReport = unsafe {
        serde_json::from_str(&take_c_string(tona_midi_subscribe_inputs_json(handle)))
            .expect("parse subscribe report")
    };
    assert_eq!(
        sub_report.subscribed_count,
        sub_report.subscribed_port_ids.len()
    );
    assert!(
        initial_ports
            .ports
            .iter()
            .all(|port| !port.id.is_empty() && !port.name.is_empty())
    );

    // 2. Attach bidirectional controller endpoint and exercise NoteOn, NoteOff, CC, PitchBend + LED feedback.
    let name_c = CString::new("Studio Pad Controller").expect("cstring");
    // SAFETY: `handle` and `name_c` are valid.
    let pair: LoopbackPortPair = unsafe {
        serde_json::from_str(&take_c_string(tona_midi_attach_loopback_json(
            handle,
            name_c.as_ptr(),
        )))
        .expect("parse loopback pair")
    };
    let in_id_c = CString::new(pair.input_port_id.as_str()).expect("cstring");
    let out_id_c = CString::new(pair.output_port_id.as_str()).expect("cstring");

    // Verify both Input and Output ports appear in enumerated snapshot.
    // SAFETY: `handle` is live.
    let with_lb: NativeMidiPortSnapshot = unsafe {
        serde_json::from_str(&take_c_string(tona_midi_list_ports_json(handle)))
            .expect("parse updated ports")
    };
    assert!(
        with_lb
            .ports
            .iter()
            .any(|p| p.id == pair.input_port_id && p.direction == MidiPortDirection::Input)
    );
    assert!(
        with_lb
            .ports
            .iter()
            .any(|p| p.id == pair.output_port_id && p.direction == MidiPortDirection::Output)
    );

    // Push NoteOn (ch 1, C4=60, vel=112), CC74 (ch 1, val=96), PitchBend (+2048), NoteOff (0x90 vel=0).
    let packets: [(&[u8], u64); 4] = [
        (&[0x91, 60, 112], 1_000),
        (&[0xB1, 74, 96], 2_000),
        (&[0xE1, 0x00, 0x50], 3_000), // (0x50 << 7) - 8192 = 10240 - 8192 = +2048
        (&[0x91, 60, 0], 4_000),      // velocity-0 NoteOn -> canonical NoteOff
    ];
    for (pkt, ts) in packets {
        // SAFETY: `handle`, `in_id_c`, and `pkt` are valid.
        let rc = unsafe {
            tona_midi_push_loopback_input(handle, in_id_c.as_ptr(), pkt.as_ptr(), pkt.len(), ts)
        };
        assert_eq!(rc, 0);
    }

    // SAFETY: `handle` is live.
    let polled: NativeMidiPollSnapshot = unsafe {
        serde_json::from_str(&take_c_string(tona_midi_poll_events_json(handle, 64)))
            .expect("parse polled events")
    };
    assert_eq!(polled.dropped_packets, 0);
    assert_eq!(polled.events.len(), 4);
    assert_eq!(polled.events[0].kind, MidiPacketKind::NoteOn);
    assert_eq!(polled.events[0].channel, 1);
    assert_eq!(polled.events[0].data1, 60);
    assert_eq!(polled.events[0].data2, 112);
    assert_eq!(polled.events[1].kind, MidiPacketKind::ControlChange);
    assert_eq!(polled.events[1].data1, 74);
    assert_eq!(polled.events[1].data2, 96);
    assert_eq!(polled.events[2].kind, MidiPacketKind::PitchBend);
    assert_eq!(polled.events[2].pitch_bend, 2048);
    assert_eq!(polled.events[3].kind, MidiPacketKind::NoteOff);

    // Outbound controller LED (CC 21 = 127) and motorized-fader (PitchBend center 0x00, 0x40) feedback.
    let led_cc = [0xB0u8, 21, 127];
    let fader_pb = [0xE0u8, 0x00, 0x40];
    // SAFETY: All pointers valid.
    unsafe {
        assert_eq!(
            tona_midi_send_bytes(handle, out_id_c.as_ptr(), led_cc.as_ptr(), led_cc.len()),
            1
        );
        assert_eq!(
            tona_midi_send_bytes(handle, out_id_c.as_ptr(), fader_pb.as_ptr(), fader_pb.len()),
            1
        );
        // Reject malformed packet (missing status byte) and unknown port cleanly.
        let bad_pkt = [0x45u8, 0x20];
        assert_eq!(
            tona_midi_send_bytes(handle, out_id_c.as_ptr(), bad_pkt.as_ptr(), bad_pkt.len()),
            MIDI_FFI_ERR_INVALID_PACKET
        );
        let missing_port = CString::new("midir_out:999:nonexistent").expect("cstring");
        assert_eq!(
            tona_midi_send_bytes(handle, missing_port.as_ptr(), led_cc.as_ptr(), led_cc.len()),
            MIDI_FFI_ERR_PORT_NOT_FOUND
        );
    }

    // SAFETY: `handle` and `out_id_c` are valid.
    let outbound: Vec<Vec<u8>> = unsafe {
        serde_json::from_str(&take_c_string(tona_midi_drain_loopback_output_json(
            handle,
            out_id_c.as_ptr(),
        )))
        .expect("parse outbound feedback log")
    };
    assert_eq!(outbound, vec![led_cc.to_vec(), fader_pb.to_vec()]);

    // Enumerate 4-channel audio input routes via C-ABI helper.
    // SAFETY: Returns freshly allocated JSON string freed in `take_c_string`.
    let routes_json = unsafe { take_c_string(tonband_enumerate_input_routes_json(4)) };
    assert!(routes_json.contains("Stereo 1/2") && routes_json.contains("Stereo 3/4"));
    assert!(routes_json.contains("Mono 1") && routes_json.contains("Mono 4"));

    // SAFETY: Destroys live handle exactly once.
    unsafe { tona_midi_destroy(handle) };
}

#[cfg(feature = "native-midi")]
#[test]
fn midi_loopback_outbound_log_is_bounded_and_drop_closes_cleanly() {
    use tonalang::ffi_midi::{MAX_LOOPBACK_OUTBOUND_LOG, NativeMidiManager};

    let mut mgr = NativeMidiManager::new();
    let pair = mgr.attach_loopback("Bounded Controller");
    let extra = 12usize;
    for i in 0..(MAX_LOOPBACK_OUTBOUND_LOG + extra) {
        let val = (i & 0x7F) as u8;
        assert_eq!(
            mgr.send_bytes(Some(&pair.output_port_id), &[0xB0, 10, val])
                .expect("send cc"),
            1
        );
    }
    let drained = mgr
        .drain_loopback_output(&pair.output_port_id)
        .expect("drain bounded log");
    assert_eq!(drained.len(), MAX_LOOPBACK_OUTBOUND_LOG);
    assert_eq!(drained[0], vec![0xB0, 10, (extra & 0x7F) as u8]);
    drop(mgr);
}

#[test]
fn configure_audio_device_persists_routes_and_wasm_plugins_and_realtime_driver_demuxes() {
    use audio_engine::{
        RealtimeAudioConfig, RealtimeAudioDriver,
        engine::input_capture::{AudioInputChannel, InputMonitorMode, decode_wav_pcm},
    };
    use tonalang::{
        ffi::{StudioBridgeRequest, TonaNativeStudioInstance},
        studio_preferences::StudioPreferences,
    };

    let unique_dir = std::env::temp_dir().join(format!(
        "tona_m40_6_audio_prefs_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    let studio = TonaNativeStudioInstance::new(48_000.0, unique_dir.clone()).expect("studio init");

    let cfg_req: StudioBridgeRequest = serde_json::from_str(
        r#"{
            "cmd": "configure_audio_device",
            "output_device_id": "Studio Main Out",
            "input_device_id": "Studio 8ch In",
            "sample_rate": 48000,
            "buffer_size": 128,
            "input_channel_count": 8,
            "input_route": "Stereo 3/4",
            "track_input_routes": { "vox": "Mono 2", "keys": "Stereo 5/6" },
            "loaded_wasm_plugins": [
                { "id": "wasm_1", "name": "Warm Saturator", "byte_length": 128, "param_count": 3, "bypassed": false }
            ]
        }"#,
    )
    .expect("parse configure_audio_device json");
    let resp = serde_json::to_string(&studio.execute_command(cfg_req)).expect("serialize resp");
    assert!(resp.contains("\"ok\""), "unexpected response: {resp}");

    // Subsequent partial device update must never wipe input_route, track_input_routes, or loaded_wasm_plugins.
    let partial_req: StudioBridgeRequest = serde_json::from_str(
        r#"{"cmd":"configure_audio_device","sample_rate":96000,"buffer_size":64}"#,
    )
    .expect("parse partial configure_audio_device");
    let partial =
        serde_json::to_string(&studio.execute_command(partial_req)).expect("serialize partial");
    assert!(
        partial.contains("\"ok\""),
        "unexpected partial response: {partial}"
    );
    drop(studio);

    // Reopen from disk and verify persisted preferences_json in StudioPreferences SSOT.
    let reloaded = TonaNativeStudioInstance::new(48_000.0, unique_dir.clone()).expect("reload");
    let state_json =
        serde_json::to_string(&reloaded.execute_command(StudioBridgeRequest::GetStudioState))
            .expect("serialize state");
    let state_val: serde_json::Value = serde_json::from_str(&state_json).expect("state json");
    let prefs_raw = state_val["studio_state"]["metadata"]["preferences_json"]
        .as_str()
        .unwrap_or_else(|| {
            panic!(
                "preferences_json missing in studio_state keys: {:?}",
                state_val["studio_state"]
                    .as_object()
                    .map(|m| m.keys().collect::<Vec<_>>())
            )
        });
    let prefs: StudioPreferences =
        serde_json::from_str(prefs_raw).expect("parse StudioPreferences");
    assert_eq!(prefs.device.sample_rate, 96_000);
    assert_eq!(prefs.device.buffer_size, 64);
    assert_eq!(prefs.device.input_channels, 8);
    assert_eq!(prefs.device.input_route, "3/4");
    assert_eq!(
        prefs
            .device
            .track_input_routes
            .get("vox")
            .map(String::as_str),
        Some("2")
    );
    assert_eq!(
        prefs
            .device
            .track_input_routes
            .get("keys")
            .map(String::as_str),
        Some("5/6")
    );
    assert_eq!(prefs.device.loaded_wasm_plugins.len(), 1);
    assert_eq!(prefs.device.loaded_wasm_plugins[0].id, "wasm_1");
    assert_eq!(prefs.device.loaded_wasm_plugins[0].name, "Warm Saturator");
    drop(reloaded);
    if let Err(err) = std::fs::remove_dir_all(&unique_dir) {
        eprintln!("temp dir cleanup notice: {err}");
    }

    // Verify RealtimeAudioDriver full-duplex 4-channel demux across armed tracks.
    let mut driver = RealtimeAudioDriver::new_manual(RealtimeAudioConfig::default());
    driver.arm_input_track("vox", AudioInputChannel::Mono(2), InputMonitorMode::Auto);
    driver.arm_input_track(
        "synth",
        AudioInputChannel::Stereo(3, 4),
        InputMonitorMode::Auto,
    );
    driver.start_input_recording(0.0);
    let mut hw4 = Vec::with_capacity(32 * 4);
    for _ in 0..32 {
        hw4.extend_from_slice(&[0.1_f32, -0.35_f32, 0.6_f32, -0.45_f32]);
    }
    let mut out = vec![0.0_f32; 32 * 2];
    assert!(driver.process_manual_duplex_block(&hw4, 4, &mut out));
    let takes = driver.stop_input_recording(2.0, 120.0);
    assert_eq!(takes.len(), 2, "must not create spurious default_in take");
    let vox = takes
        .iter()
        .find(|t| t.track_id == "vox")
        .expect("vox take");
    let (vox_pcm, _, vox_ch) = decode_wav_pcm(&vox.wav_bytes).expect("vox wav");
    assert_eq!(vox_ch, 1);
    assert_eq!(vox_pcm.len(), 32);
    assert!(vox_pcm.iter().all(|s| (*s - (-0.35)).abs() < 1e-3));
    let synth = takes
        .iter()
        .find(|t| t.track_id == "synth")
        .expect("synth take");
    let (synth_pcm, _, synth_ch) = decode_wav_pcm(&synth.wav_bytes).expect("synth wav");
    assert_eq!(synth_ch, 2);
    assert_eq!(synth_pcm.len(), 64);
    assert!((synth_pcm[0] - 0.6).abs() < 1e-3 && (synth_pcm[1] - (-0.45)).abs() < 1e-3);
}
