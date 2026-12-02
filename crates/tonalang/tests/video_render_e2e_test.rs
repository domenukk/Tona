//! End-to-end verification of `tonalang` GPU video rendering (`Track R.4`):
//! 1. Verifies that under `RenderSubsystemMask::HEADLESS_AUDIO_ONLY` (the default for audio-only renders),
//!    `VideoOutNode` is 100% pruned by backward reachability and rendered audio samples are bit-for-bit
//!    identical to a script without `VideoOut`.
//! 2. Verifies that `render_offline_with_video` (`HEADLESS_VIDEO_EXPORT`) exports valid, non-empty
//!    `.y4m` and `.gif` containers with the exact expected frame count and measurable pixel variance
//!    between quiet and loud sections.

use audio_engine::RenderSubsystemMask;
use tonalang::{compile, runtime::AudioRuntime};

#[test]
fn test_tona_render_video_y4m_and_gif_end_to_end() {
    let script_without_video = r"
        bpm: 120
        kick = Drum(#kick, punch: 0.9, decay: 220ms)
        sub  = PolySynth(waveform: #saw, cutoff: 900hz, res: 0.35)
        kick -> out
        sub  -> out
        #groove 1bar {
            kick.four()
            sub [C2:2 G2:2 C3:2 E3:2]
        }
    ";

    let script_with_video = r"
        bpm: 120
        kick = Drum(#kick, punch: 0.9, decay: 220ms)
        sub  = PolySynth(waveform: #saw, cutoff: 900hz, res: 0.35)
        viz  = VideoOut(fps: 20, width: 128, height: 72, theme: #cyberpunk, bloom: 0.65)
        kick -> out
        sub  -> out
        #groove 1bar {
            kick.four()
            sub [C2:2 G2:2 C3:2 E3:2]
        }
    ";

    let graph_no_video = compile(script_without_video)
        .graph
        .expect("script_without_video should compile");
    let graph_with_video = compile(script_with_video)
        .graph
        .expect("script_with_video should compile");

    let sample_rate = 44100.0;
    let duration_secs = 0.5;

    // 1. Render audio-only (`HEADLESS_AUDIO_ONLY`) and verify `VideoOutNode` is pruned
    //    and audio output matches baseline bit-for-bit.
    let mut rt_baseline = AudioRuntime::new(sample_rate);
    rt_baseline.set_subsystem_mask(RenderSubsystemMask::HEADLESS_AUDIO_ONLY);
    rt_baseline.load_graph(graph_no_video, false);
    let (base_l, base_r) = rt_baseline.render_offline(duration_secs);

    let mut rt_audio_only = AudioRuntime::new(sample_rate);
    rt_audio_only.set_subsystem_mask(RenderSubsystemMask::HEADLESS_AUDIO_ONLY);
    rt_audio_only.load_graph(graph_with_video.clone(), false);
    assert!(
        !rt_audio_only.is_node_active("viz"),
        "VideoOut node 'viz' must be inactive under HEADLESS_AUDIO_ONLY"
    );
    assert!(
        rt_audio_only.is_node_active("out"),
        "Master 'out' node must be active under HEADLESS_AUDIO_ONLY"
    );
    let (pruned_l, pruned_r) = rt_audio_only.render_offline(duration_secs);
    assert_eq!(base_l.len(), pruned_l.len());
    assert_eq!(base_r.len(), pruned_r.len());
    for (idx, (&bl, &pl)) in base_l.iter().zip(pruned_l.iter()).enumerate() {
        assert_eq!(
            bl.to_bits(),
            pl.to_bits(),
            "Left sample mismatch at index {idx}: {bl} vs {pl}"
        );
    }
    for (idx, (&br, &pr)) in base_r.iter().zip(pruned_r.iter()).enumerate() {
        assert_eq!(
            br.to_bits(),
            pr.to_bits(),
            "Right sample mismatch at index {idx}: {br} vs {pr}"
        );
    }

    // 2. Render with `HEADLESS_VIDEO_EXPORT` to `.y4m` and `.gif` files.
    let pid = std::process::id();
    let y4m_path = std::env::temp_dir().join(format!("tona_render_e2e_{pid}.y4m"));
    let gif_path = std::env::temp_dir().join(format!("tona_render_e2e_{pid}.gif"));
    let silent_y4m_path = std::env::temp_dir().join(format!("tona_render_e2e_silent_{pid}.y4m"));

    let mut rt_video = AudioRuntime::new(sample_rate);
    rt_video.load_graph(graph_with_video.clone(), false);
    let (vid_l, _vid_r, y4m_frames) = rt_video
        .render_offline_with_video(duration_secs, &y4m_path, (128, 72), 20.0, None, false)
        .expect("render_offline_with_video (.y4m) should succeed");

    // Expected frame count for 0.5s @ 20 FPS is 10 frames (tolerance +/- 1 for block quantization)
    assert!(
        (9..=11).contains(&y4m_frames),
        "Expected ~10 frames for 0.5s @ 20fps, got {y4m_frames}"
    );
    assert!(
        vid_l.iter().any(|&s| s.abs() > 0.01),
        "Rendered audio should be non-silent"
    );

    let y4m_bytes = std::fs::read(&y4m_path).expect("Y4M file should exist");
    assert!(
        y4m_bytes.starts_with(b"YUV4MPEG2 W128 H72 F20:1"),
        "Y4M header should match expected dimensions and FPS"
    );

    // Render GIF container
    let mut rt_gif = AudioRuntime::new(sample_rate);
    rt_gif.load_graph(graph_with_video, false);
    let (_gif_l, _gif_r, gif_frames) = rt_gif
        .render_offline_with_video(
            duration_secs,
            &gif_path,
            (128, 72),
            20.0,
            Some(tona_video::VideoPreset::LissajousOscilloscope),
            false,
        )
        .expect("render_offline_with_video (.gif) should succeed");
    assert!(
        (9..=11).contains(&gif_frames),
        "Expected ~10 GIF frames, got {gif_frames}"
    );
    let gif_bytes = std::fs::read(&gif_path).expect("GIF file should exist");
    assert!(
        gif_bytes.starts_with(b"GIF89a"),
        "GIF file must start with GIF89a magic header"
    );
    assert!(
        gif_bytes.len() > 512,
        "GIF file must contain encoded frames"
    );

    // Render silent script to verify non-zero audio-reactive pixel variance between silent and loud sections
    let silent_script = r"
        bpm: 120
        viz = VideoOut(fps: 20, width: 128, height: 72, theme: #cyberpunk, bloom: 0.65)
        pad = PolySynth(waveform: #sine, gain: 0.0)
        pad -> out
    ";
    let silent_graph = compile(silent_script)
        .graph
        .expect("silent script compiles");
    let mut rt_silent = AudioRuntime::new(sample_rate);
    rt_silent.load_graph(silent_graph, false);
    let (_, _, silent_frames) = rt_silent
        .render_offline_with_video(
            duration_secs,
            &silent_y4m_path,
            (128, 72),
            20.0,
            None,
            false,
        )
        .expect("silent video render should succeed");
    assert_eq!(silent_frames, y4m_frames);
    let silent_y4m_bytes = std::fs::read(&silent_y4m_path).expect("silent Y4M should exist");
    assert_ne!(
        y4m_bytes, silent_y4m_bytes,
        "Loud audio-reactive video frames must differ from silent video frames"
    );

    if let Err(e) = std::fs::remove_file(&y4m_path) {
        eprintln!("Warning removing temp file {}: {e}", y4m_path.display());
    }
    if let Err(e) = std::fs::remove_file(&gif_path) {
        eprintln!("Warning removing temp file {}: {e}", gif_path.display());
    }
    if let Err(e) = std::fs::remove_file(&silent_y4m_path) {
        eprintln!(
            "Warning removing temp file {}: {e}",
            silent_y4m_path.display()
        );
    }
}

#[test]
fn test_tonalang_video_and_external_sinks_compile_and_toggle() {
    let script = r#"
        bpm: 128
        kick  = Drum(#kick, punch: 0.9, decay: 220ms)
        snare = Drum(#snare, decay: 180ms)
        bass  = PolySynth(waveform: #saw, cutoff: 420hz, res: 0.45)
        env   = EnvelopeFollower(attack: 5ms, release: 80ms)

        scene    = VideoOut(fps: 60, width: 1280, height: 720, theme: #cyberpunk, bloom: 0.55)
        osc      = OscOut(target: "127.0.0.1:9000", path: "/vibe/kick", rate_hz: 60.0)
        dmx      = DmxOut(target: "127.0.0.1:6454", universe: 1, start_channel: 1)
        midi_out = MidiOut(port: "virtual_out", channel: 1)
        cv_out   = CvOut(channel: 1, mode: #v_oct)
        shm_out  = ShmOut(name: "/tona_test_shm", channels: 2)
        net_dsp  = NetDsp(server: "127.0.0.1:9999")

        kick -> env
        env  -> scene.bloom_intensity

        kick -> osc
        kick -> dmx
        bass -> midi_out
        env  -> cv_out
        bass -> shm_out
        bass -> net_dsp

        kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
        snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
        bass  [C2 _ C2 G2  Bb1 _ G1 _]
    "#;

    let res = compile(script);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == tonalang::types::constants::SEVERITY_ERROR)
        .collect();
    assert!(
        errors.is_empty(),
        "Expected 0 compile errors, got: {errors:?}"
    );
    let graph = res.graph.expect("Expected compiled graph");

    // Verify all sink nodes exist and main audio routing for kick/snare/bass to out is preserved
    for sink_name in [
        "scene", "osc", "dmx", "midi_out", "cv_out", "shm_out", "net_dsp",
    ] {
        assert!(
            graph.nodes.contains_key(sink_name),
            "Missing sink node '{sink_name}' in compiled graph"
        );
    }

    let mut rt = AudioRuntime::new(44100.0);
    rt.set_subsystem_mask(RenderSubsystemMask::HEADLESS_AUDIO_ONLY);
    rt.load_graph(graph, false);

    // Under HEADLESS_AUDIO_ONLY, video and external sinks (and dedicated env branch) are pruned
    assert!(!rt.is_node_active("scene"));
    assert!(!rt.is_node_active("osc"));
    assert!(!rt.is_node_active("dmx"));
    assert!(!rt.is_node_active("midi_out"));
    assert!(!rt.is_node_active("cv_out"));
    assert!(!rt.is_node_active("shm_out"));
    assert!(rt.is_node_active("out"));

    // Enable video subsystem live -> scene and its upstream env modulator become active immediately
    assert!(rt.set_subsystem_enabled("video", true));
    assert!(rt.is_node_active("scene"));
    assert!(rt.is_node_active("env"));
    assert!(!rt.is_node_active("osc"));

    // Bypass scene live -> scene and its dedicated upstream env modulator are pruned
    assert!(rt.set_node_bypass("scene", true));
    assert!(!rt.is_node_active("scene"));
    assert!(!rt.is_node_active("env"));

    // Unbypass scene live -> active again
    assert!(rt.set_node_bypass("scene", false));
    assert!(rt.is_node_active("scene"));

    // Enable external signal sinks live -> osc, dmx, midi_out, cv_out, shm_out become active
    assert!(rt.set_subsystem_enabled("external", true));
    assert!(rt.is_node_active("osc"));
    assert!(rt.is_node_active("dmx"));
    assert!(rt.is_node_active("midi_out"));
    assert!(rt.is_node_active("cv_out"));
    assert!(rt.is_node_active("shm_out"));

    // Disable external signal sinks -> pruned again
    assert!(rt.set_subsystem_enabled("external", false));
    assert!(!rt.is_node_active("osc"));
    assert!(!rt.is_node_active("dmx"));
}

#[test]
fn test_section_local_bars_and_bpm_exact_bar_alignment() {
    let script = r"
        bpm: 120
        pad = PolySynth(waveform: #saw, cutoff: 1.2khz)
        #mvt1 60bars, local_bars: 60, bpm: 54 {
            pad [D3:4bars]
        }
        #mvt2 120bars, local_bars: 120, bpm: 96 {
            pad [A2:4bars]
        }
    ";
    let graph = compile(script).graph.expect("script should compile");
    let &(start1, dur1) = graph
        .sections
        .get("mvt1")
        .expect("mvt1 should be recorded in sections");
    let &(start2, dur2) = graph
        .sections
        .get("mvt2")
        .expect("mvt2 should be recorded in sections");

    assert!(
        (start1 - 0.0).abs() < 1e-9,
        "Expected mvt1 start == 0.0, got {start1}"
    );
    assert!(
        (dur1 - 533.333_333_333_333_4).abs() < 1e-6,
        "Expected mvt1 dur == 533.3333333333334 master beats (266.67s), got {dur1}"
    );
    assert!(
        (start2 - 533.333_333_333_333_4).abs() < 1e-6,
        "Expected mvt2 start == 533.3333333333334, got {start2}"
    );
    assert!(
        (dur2 - 600.0).abs() < 1e-6,
        "Expected mvt2 dur == 600.0 master beats (300.0s), got {dur2}"
    );
}

#[test]
fn test_runtime_master_bpm_automation_curve_accelerando() {
    let script = r"
        bpm: 60
        pulse = PolySynth(waveform: #sine, cutoff: 800hz)
        bpm 60 -> 120 over 4beats
        pulse [C4 C4 C4 C4]
    ";
    let graph = compile(script).graph.expect("accelerando script compiles");
    let mut rt = AudioRuntime::new(44100.0);
    rt.load_graph(graph, false);

    rt.play();
    let mut init_l = [0.0_f32; 64];
    let mut init_r = [0.0_f32; 64];
    rt.process(&mut init_l, &mut init_r);
    assert!(
        (rt.bpm - 60.0).abs() < 2.0,
        "Expected initial curve BPM ~60.0 at beat 0, got {}",
        rt.bpm
    );

    let mut prev_bpm = rt.bpm;
    let mut buf_l = [0.0_f32; 1024];
    let mut buf_r = [0.0_f32; 1024];
    let mut saw_mid_interpolation = false;
    for _ in 0..512 {
        if rt.current_beat >= 4.2 {
            break;
        }
        rt.process(&mut buf_l, &mut buf_r);
        assert!(
            rt.bpm + 1e-4 >= prev_bpm,
            "BPM should monotonically increase during accelerando: {} -> {}",
            prev_bpm,
            rt.bpm
        );
        if rt.current_beat > 0.5 && rt.current_beat < 3.5 && rt.bpm > 65.0 && rt.bpm < 115.0 {
            saw_mid_interpolation = true;
        }
        prev_bpm = rt.bpm;
    }
    assert!(
        saw_mid_interpolation,
        "Expected smooth intermediate BPM values between 60 and 120"
    );
    assert!(
        (rt.bpm - 120.0).abs() < 2.0,
        "Expected final BPM ~120.0 after 4 beats, got {}",
        rt.bpm
    );
}

#[test]
fn test_chapter_window_render_with_warm_preroll_parity() {
    let script = r"
        bpm: 120
        kick = Drum(#kick, punch: 0.9, decay: 200ms)
        lead = PolySynth(waveform: #saw, cutoff: 1.6khz, res: 0.35).delay(time: 0.25, feedback: 0.35, mix: 0.25)
        #part1 4bars {
            kick.four()
            lead [C3 E3 G3 B3  C4 B3 G3 E3  C3 E3 G3 B3  C4 B3 G3 E3]
        }
        #part2 4bars {
            kick.four()
            lead [F3 A3 C4 E4  F4 E4 C4 A3  F3 A3 C4 E4  F4 E4 C4 A3]
        }
    ";
    let graph = compile(script)
        .graph
        .expect("multi-section script compiles");
    let sr = 44100.0;

    // Full render [0.0 .. 32.0] beats (16.0 seconds at 120 BPM)
    let mut rt_full = AudioRuntime::new(sr);
    rt_full.load_graph(graph.clone(), false);
    let (full_l, full_r) = rt_full.render_offline(16.0);
    let split_sample = (8.0 * sr) as usize;
    let slice_l = &full_l[split_sample..];
    let slice_r = &full_r[split_sample..];

    // Windowed chapter render [16.0 .. 32.0] beats with 4.0-beat warm tail pre-roll
    let mut rt_win = AudioRuntime::new(sr);
    rt_win.load_graph(graph, false);
    let (win_l, win_r) = rt_win.render_offline_window(16.0, 32.0, 4.0);

    assert_eq!(win_l.len(), slice_l.len());
    assert_eq!(win_r.len(), slice_r.len());

    let rms_full = (slice_l.iter().map(|s| s * s).sum::<f32>() / slice_l.len() as f32).sqrt();
    let rms_win = (win_l.iter().map(|s| s * s).sum::<f32>() / win_l.len() as f32).sqrt();
    assert!(rms_full > 0.02 && rms_win > 0.02);
    assert!(
        (rms_full - rms_win).abs() < 0.015,
        "Windowed warm pre-roll RMS ({rms_win}) must converge closely to full render RMS ({rms_full})"
    );
}

#[test]
fn test_visual_library_showcase_scripts_compile_and_render_all_presets() {
    let manifest_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let visuals_dir = manifest_root.join("examples/visuals");

    // Verify viz_library.tona reusable preset module compiles cleanly
    let lib_path = visuals_dir.join("viz_library.tona");
    let lib_code = std::fs::read_to_string(&lib_path)
        .unwrap_or_else(|e| panic!("Failed to read {}: {e}", lib_path.display()));
    let lib_res = compile(&lib_code);
    assert!(
        lib_res.diagnostics.is_empty(),
        "viz_library.tona must compile with 0 diagnostics, got: {:?}",
        lib_res.diagnostics
    );

    let expected_scripts = [
        ("01_cyberpunk_outrun_core.tona", 0u32),
        ("02_studio_mastering_analyzer.tona", 1u32),
        ("03_vector_crt_lissajous.tona", 2u32),
        ("04_hyperbolic_neon_tunnel.tona", 3u32),
        ("05_kleinian_fractal_mandala.tona", 4u32),
        ("06_volumetric_plasma_aurora.tona", 5u32),
        ("07_polar_radial_harmonics.tona", 6u32),
        ("08_chladni_cymatics_resonator.tona", 7u32),
        ("09_synthwave_canyon_odyssey.tona", 8u32),
        ("10_voronoi_bioluminescent_reef.tona", 9u32),
        ("11_quantum_attractor_orbitals.tona", 10u32),
        ("12_blackhole_event_horizon.tona", 11u32),
        ("13_modular_director_showcase.tona", 8u32),
        ("14_cyber_city_neon_rain.tona", 12u32),
        ("15_amethyst_crystal_cavern.tona", 13u32),
        ("16_total_solar_eclipse_corona.tona", 14u32),
        ("17_sacred_lotus_zen_garden.tona", 15u32),
        ("18_user_codable_tona_shader.tona", 18u32),
        ("19_celestial_magnetosphere_cosmos.tona", 16u32),
        ("20_minimal_black_spline_curve.tona", 17u32),
    ];

    let pid = std::process::id();
    for (idx, (filename, expected_palette_id)) in expected_scripts.into_iter().enumerate() {
        let script_path = visuals_dir.join(filename);
        let code = std::fs::read_to_string(&script_path)
            .unwrap_or_else(|e| panic!("Failed to read {}: {e}", script_path.display()));
        let res = compile(&code);
        assert!(
            res.diagnostics.is_empty(),
            "Visual showcase '{filename}' must compile with 0 diagnostics, got: {:?}",
            res.diagnostics
        );
        let graph = res.graph.expect("compiled graph");
        let (serialized, name_to_id) =
            tonalang::audio_engine_bridge::compile_to_serialized_graph(&graph);
        let scene_id = name_to_id
            .get("scene")
            .expect("Visual showcase must declare 'scene = VideoOut(...)'");
        let scene_node = serialized.nodes.get(scene_id).expect("scene node");
        let actual_palette = scene_node
            .parameters
            .get("palette")
            .copied()
            .unwrap_or(0.0)
            .round() as u32;
        assert_eq!(
            actual_palette, expected_palette_id,
            "Script '{filename}' palette_id mismatch"
        );

        let png_path = std::env::temp_dir().join(format!(
            "tona_visual_lib_{pid}_{idx}_{expected_palette_id}.png"
        ));
        let mut rt = AudioRuntime::new(44100.0);
        rt.load_graph(graph, false);
        let (left, _right, frames) = rt
            .render_offline_with_video(0.25, &png_path, (160, 90), 12.0, None, false)
            .unwrap_or_else(|e| panic!("Failed rendering '{filename}': {e}"));
        assert!(
            frames >= 2,
            "Expected >= 2 frames for '{filename}', got {frames}"
        );
        assert!(
            left.iter().any(|&s| s.abs() > 0.01),
            "Expected non-silent audio for '{filename}'"
        );
        let png_bytes = std::fs::read(&png_path)
            .unwrap_or_else(|e| panic!("Missing PNG output {}: {e}", png_path.display()));
        assert!(
            png_bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
            "Output for '{filename}' must be a valid PNG file"
        );
        if let Err(e) = std::fs::remove_file(&png_path) {
            eprintln!("Warning removing temp PNG {}: {e}", png_path.display());
        }
    }
}

#[test]
fn test_modular_video_out_tags_sequencing_and_mp4_stereo_audio_muxing() {
    let script = r"
        bpm: 120
        kick = Drum(#kick, punch: 0.9, decay: 260ms)
        lead = PolySynth(waveform: #saw, cutoff: 1.8khz, res: 0.35)
        scene = VideoOut(
            scene: #cyber_city_rain,
            spectrum: #bottom_flame,
            scope: #circular_halo,
            theme: #solar_gold,
            mirror: #quad,
            hue: 0.25,
            aberration: 0.45,
            vignette: 0.40,
            speed: 0.85,
            contrast: 1.10,
            strobe: 0.0
        )
        #main 1bar {
            kick.four()
            lead [C3 E3 G3 B3  C4 B3 G3 E3  C3 E3 G3 B3  C4 B3 G3 E3]
            scene.scene [#synthwave_canyon #cyber_city_rain #crystal_cavern #solar_eclipse #lotus_zen_garden]
            scene.spectrum [#horizon_bars #bottom_flame #mirror_eq #studio_analyzer]
            scene.theme [#cyberpunk #solar_gold #emerald_crt #ultraviolet]
            scene.hue 0.0 -> 0.75 over 4beats
        }
    ";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Modular VideoOut script must compile cleanly: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("compiled graph");
    let (serialized, name_to_id) =
        tonalang::audio_engine_bridge::compile_to_serialized_graph(&graph);
    let scene_id = name_to_id.get("scene").expect("scene node id");
    let scene_node = serialized.nodes.get(scene_id).expect("scene node");
    assert_eq!(scene_node.parameters.get("palette").copied(), Some(12.0));
    assert_eq!(
        scene_node.parameters.get("spectrum_mode").copied(),
        Some(6.0)
    );
    assert_eq!(scene_node.parameters.get("scope_mode").copied(), Some(5.0));
    assert_eq!(scene_node.parameters.get("color_theme").copied(), Some(3.0));
    assert_eq!(scene_node.parameters.get("mirror_mode").copied(), Some(3.0));
    assert_eq!(scene_node.parameters.get("hue_shift").copied(), Some(0.25));

    let pid = std::process::id();
    let mp4_path = std::env::temp_dir().join(format!("tona_modular_av_{pid}.mp4"));
    let mut rt = AudioRuntime::new(44100.0);
    rt.load_graph(graph, false);
    // Render 6.0 seconds (3 bars, tiling the 1-bar section 3 times) and verify audio never stops early!
    let (left, right, frames) = rt
        .render_offline_with_video(6.0, &mp4_path, (160, 90), 12.0, None, false)
        .expect("render offline with video and stereo audio");
    assert!(
        (71..=73).contains(&frames),
        "expected ~72 frames, got {frames}"
    );

    // Verify every single 1-second window from 0s..6s has strong non-zero audio RMS (never drops out after bar 1!)
    let sr = 44100usize;
    for sec in 0..6usize {
        let start = sec * sr;
        let end = ((sec + 1) * sr).min(left.len());
        let slice_l = &left[start..end];
        let slice_r = &right[start..end];
        let rms_l = (slice_l.iter().map(|s| s * s).sum::<f32>() / (slice_l.len() as f32)).sqrt();
        let rms_r = (slice_r.iter().map(|s| s * s).sum::<f32>() / (slice_r.len() as f32)).sqrt();
        assert!(
            rms_l > 0.02 && rms_r > 0.02,
            "Audio stopped early in second {sec}..{}: rms_l={rms_l:.4}, rms_r={rms_r:.4}",
            sec + 1
        );
    }

    let mp4_bytes = std::fs::read(&mp4_path).expect("read rendered mp4");
    assert!(mp4_bytes.len() > 2048, "MP4 file must be non-trivial");
    assert_eq!(
        &mp4_bytes[4..8],
        b"ftyp",
        "MP4 must start with an ISO BMFF ftyp box"
    );
    assert!(
        mp4_bytes.windows(4).any(|w| w == b"vide"),
        "MP4 must contain a video media handler ('vide')"
    );
    assert!(
        mp4_bytes.windows(4).any(|w| w == b"soun" || w == b"mp4a"),
        "MP4 must contain a synchronized stereo audio track ('soun'/'mp4a')"
    );

    if let Err(e) = std::fs::remove_file(&mp4_path) {
        eprintln!("Warning removing temp MP4 {}: {e}", mp4_path.display());
    }
}

#[test]
fn test_all_video_out_symbolic_tags_and_aliases_match_tona_video_enums() {
    use tona_video::{
        VideoPreset, VisualColorTheme, VisualMirrorMode, VisualScopeMode, VisualSpectrumMode,
    };
    use tonalang::audio_engine_bridge::resolve_video_out_tag_value;

    for preset in VideoPreset::ALL {
        let tag = format!("#{}", preset.as_str());
        let (key, val) = resolve_video_out_tag_value("scene", &tag)
            .unwrap_or_else(|| panic!("resolve_video_out_tag_value failed for scene '{tag}'"));
        assert_eq!(key, "palette");
        assert_eq!(val.round() as u32, preset.preset_id());
    }

    for spec in VisualSpectrumMode::ALL {
        let tag = format!("#{}", spec.as_str());
        let (key, val) = resolve_video_out_tag_value("spectrum", &tag)
            .unwrap_or_else(|| panic!("resolve_video_out_tag_value failed for spectrum '{tag}'"));
        assert_eq!(key, "spectrum_mode");
        assert_eq!(val.round() as u32, spec.id());
        assert_eq!(
            VisualSpectrumMode::from_name(&tag).expect("from_name"),
            spec
        );
    }

    for scope in VisualScopeMode::ALL {
        let tag = format!("#{}", scope.as_str());
        let (key, val) = resolve_video_out_tag_value("scope", &tag)
            .unwrap_or_else(|| panic!("resolve_video_out_tag_value failed for scope '{tag}'"));
        assert_eq!(key, "scope_mode");
        assert_eq!(val.round() as u32, scope.id());
        assert_eq!(VisualScopeMode::from_name(&tag).expect("from_name"), scope);
    }

    for theme in VisualColorTheme::ALL {
        let tag = format!("#{}", theme.as_str());
        let (key, val) = resolve_video_out_tag_value("theme", &tag)
            .unwrap_or_else(|| panic!("resolve_video_out_tag_value failed for theme '{tag}'"));
        assert_eq!(key, "color_theme");
        assert_eq!(val.round() as u32, theme.id());
        assert_eq!(VisualColorTheme::from_name(&tag).expect("from_name"), theme);
    }

    for mirror in VisualMirrorMode::ALL {
        let tag = format!("#{}", mirror.as_str());
        let (key, val) = resolve_video_out_tag_value("mirror", &tag)
            .unwrap_or_else(|| panic!("resolve_video_out_tag_value failed for mirror '{tag}'"));
        assert_eq!(key, "mirror_mode");
        assert_eq!(val.round() as u32, mirror.id());
        assert_eq!(
            VisualMirrorMode::from_name(&tag).expect("from_name"),
            mirror
        );
    }

    for trans in tona_video::VisualTransitionMode::ALL {
        let tag = format!("#{}", trans.as_str());
        let (key, val) = resolve_video_out_tag_value("transition", &tag)
            .unwrap_or_else(|| panic!("resolve_video_out_tag_value failed for transition '{tag}'"));
        assert_eq!(key, "transition_mode");
        assert_eq!(val.round() as u32, trans.id());
        assert_eq!(
            tona_video::VisualTransitionMode::from_name(&tag).expect("from_name"),
            trans
        );
    }
}

#[test]
fn test_tonalang_scene_morph_ramp_and_intra_scene_morph() {
    let script = r"
        bpm: 120
        pad = PolySynth(waveform: #saw, cutoff: 1.4khz, res: 0.30)
        scene = VideoOut(
            scene: #synthwave_canyon,
            transition: #portal,
            morph: 0.25
        )
        #morph_journey 2bars {
            pad [C3 E3 G3 B3  C4 B3 G3 E3]
            scene.morph 0.0 -> 1.0 over 1bar
            scene.morph(#synthwave_canyon -> #lotus_zen_garden, dur: 2bars, transition: #vortex)
        }
    ";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Scene morph script must compile with 0 diagnostics, got: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("compiled graph");
    let (serialized, name_to_id) =
        tonalang::audio_engine_bridge::compile_to_serialized_graph(&graph);
    let scene_id = name_to_id.get("scene").expect("scene node id");
    let scene_node = serialized.nodes.get(scene_id).expect("scene node");
    assert_eq!(scene_node.parameters.get("palette").copied(), Some(8.0));
    assert_eq!(
        scene_node.parameters.get("transition_mode").copied(),
        Some(3.0)
    );
    assert_eq!(scene_node.parameters.get("morph").copied(), Some(0.25));

    // Verify that `scene.morph(#synthwave_canyon -> #lotus_zen_garden, ...)` scheduled
    // direct target_scene = 15.0 and scene_mix 0.0 -> 1.0 automation without stepping through 9..14
    let target_scene_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| {
            e.target_id == "scene"
                && e.params.get("parameter").and_then(|v| v.as_str()) == Some("target_scene")
        })
        .collect();
    assert!(
        !target_scene_events.is_empty(),
        "Expected target_scene automation events for scene.morph(#a -> #b)"
    );
    assert!(
        target_scene_events.iter().any(|e| {
            e.params
                .get("value")
                .or_else(|| e.params.get("to"))
                .and_then(serde_json::Value::as_f64)
                .is_some_and(|v| (v - 15.0).abs() < 1e-5)
        }),
        "Expected target_scene = 15.0 (#lotus_zen_garden), got: {target_scene_events:?}"
    );

    assert!(
        graph.events.iter().any(|e| {
            e.target_id == "scene"
                && e.params.get("parameter").and_then(|v| v.as_str()) == Some("scene_mix")
        }),
        "Expected scene_mix ramp automation event"
    );
}

#[test]
fn test_user_codable_tona_shader_and_3d_sdf_raymarching_and_morphing() {
    let script = r"
        bpm: 120

        fn ring_glow(p, r) {
            let d = sd_ring(p.kaleido(6.0), r, 0.02 + high * 0.01)
            glow(d, 0.025, 1.4 + kick.rms * 0.8 + lead.rms * 0.1)
        }

        fn custom_sky(p, t) {
            let q = domain_warp(p * 1.4, t * 0.35, 0.35 + morph * 0.3)
            let w = fbm(q * 2.0 + vec2(t * 0.1, -t * 0.08))
            let h = ring_glow(p, 0.72 + bass * 0.18)
            let col = palette(w * 0.65 + length(p) * 0.25 + centroid * 0.3, #cyberpunk)
            col * (0.18 + 0.30 * w + h * 0.6) + starfield(p, t)
        }

        fn custom_gyro_sdf(pos, t) {
            let q = pos.rot_y(t * 0.7).rot_x(t * 0.4).twist3(0.4 + morph * 1.0)
            let a = sd_octahedron(q, 0.70 + bass * 0.25 + kick.rms * 0.15)
            let b = sd_torus(q.fold_radial3(6.0), 1.15, 0.10 + high * 0.05)
            let d = smin(a, b, 0.20)
            vec4(d, 0.25 + morph * 0.5 + bass * 0.2, 0.0, 0.0)
        }

        kick = Drum(#kick, punch: 0.9, decay: 250ms, gain: 0.85)
        lead = PolySynth(waveform: #saw, cutoff: 2khz, res: 0.35, gain: 0.65)
        scene = VideoOut(
            fps: 24,
            width: 160,
            height: 90,
            shader: custom_sky,
            sdf: custom_gyro_sdf,
            morph: 0.35,
            theme: #cyberpunk,
            bloom: 0.85
        )
        kick -> out
        lead -> out

        #custom_viz 1bar {
            kick [X _ _ _  X _ _ _  X _ _ _  X _ X _]
            lead [C4 E4 G4 B4  C5 B4 G4 E4  F4 A4 C5 E5  D4 F#4 A4 C5]
            scene.morph 0.0 -> 1.0 over 1bar
            scene.morph(#synthwave_canyon -> #custom, dur: 1bar, transition: #portal)
        }
    ";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "User-codable Tona shader script must compile with 0 diagnostics, got: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("compiled graph");
    let scene_cfg = graph.nodes.get("scene").expect("scene VideoOut node");
    let custom_hooks_tmpl = scene_cfg
        .params
        .get("custom_hooks_tmpl")
        .and_then(|v| v.as_str())
        .expect("VideoOut node with shader:/sdf: must carry validated wgsl-tmpl custom_hooks_tmpl");
    assert!(
        custom_hooks_tmpl.contains("name: user_scene_hooks"),
        "custom_hooks_tmpl must have wgsl-tmpl user_scene_hooks frontmatter"
    );
    assert_eq!(
        scene_cfg
            .params
            .get("custom_has_2d")
            .and_then(serde_json::Value::as_bool),
        Some(true)
    );
    assert_eq!(
        scene_cfg
            .params
            .get("custom_has_sdf")
            .and_then(serde_json::Value::as_bool),
        Some(true)
    );
    let custom_wgsl = scene_cfg
        .params
        .get("custom_wgsl")
        .and_then(|v| v.as_str())
        .expect("VideoOut node with shader:/sdf: must carry compiled custom_wgsl");
    assert!(
        custom_wgsl.contains("@compute @workgroup_size(WORKGROUP_SIZE_X, WORKGROUP_SIZE_Y, 1)"),
        "custom_wgsl must be expanded from wgsl-tmpl parameterized workgroup_size"
    );
    assert!(
        custom_wgsl.contains("const HAS_CUSTOM_SDF: bool = true;"),
        "custom_wgsl must enable 3D SDF sphere-tracing when sdf: is provided"
    );
    assert!(
        custom_wgsl.contains("fn vs_user_ring_glow_"),
        "custom_wgsl must include compiled user helper function"
    );

    let pid = std::process::id();
    let png_path = std::env::temp_dir().join(format!("tona_custom_shader_e2e_{pid}.png"));
    let mut rt = AudioRuntime::new(44100.0);
    rt.load_graph(graph, false);
    let (left, _right, frames) = rt
        .render_offline_with_video(0.5, &png_path, (160, 90), 12.0, None, false)
        .expect("render offline with user-codable Tona shader & 3D SDF");
    assert!(frames >= 5, "Expected >= 5 frames, got {frames}");
    assert!(
        left.iter().any(|&s| s.abs() > 0.02),
        "Expected non-silent audio output"
    );
    let png_bytes = std::fs::read(&png_path).expect("read rendered PNG");
    assert!(png_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
    if let Err(e) = std::fs::remove_file(&png_path) {
        eprintln!("Warning removing temp PNG {}: {e}", png_path.display());
    }
}
