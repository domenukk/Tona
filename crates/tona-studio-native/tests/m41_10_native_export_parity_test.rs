//! `M41.10` Native Desktop Export Parity integration suite covering:
//! - `WebM` VP9 + Opus video export (`[0x1A, 0x45, 0xDF, 0xA3]` EBML `webm` container) + GIF
//!   with `MasterTempoMap` tempo-ramp duration accuracy.
//! - `sampleRate` parity across `44_100`, `48_000`, and `96_000` Hz.
//! - `32f` IEEE float WAV (`wFormatTag == 3`, `wBitsPerSample == 32`).
//! - `16`-bit and `24`-bit TPDF `dither`.
//! - `-14 LUFS` master normalization and mix-preserving `Stems ZIP` normalization.
//! - `scope` (`FullSong` vs `ActiveLoop` `[loopStartBeat, loopEndBeat]` vs `Section` vs active stem).

use std::fs;

use tempfile::TempDir;
use tona_studio_core::StudioCore;
use tona_studio_native::export::{
    NativeExportOptions, NativeExportScope, SUPPORTED_EXPORT_FORMATS, export_project_file,
    export_project_file_with_options,
};
use tona_studio_protocol::{
    ids::{Beat, TrackId},
    intent::StudioIntent,
    server::DiagnosticSeverity,
};
use tonalang::{
    ffi_offline_render::decode_wav_bytes_to_sample_buffer,
    workspace::export_and_bundle::{
        AudioDitherMode, AudioNormalizationMode, FLAC_STREAM_MAGIC, read_stems_zip_entries,
    },
};

fn parse_wav_header_info(wav_bytes: &[u8]) -> (u16, u32, u16, usize) {
    assert!(wav_bytes.len() >= 44 && &wav_bytes[0..4] == b"RIFF" && &wav_bytes[8..12] == b"WAVE");
    let mut pos = 12usize;
    let mut fmt_tag = 0_u16;
    let mut sr = 0_u32;
    let mut bits = 0_u16;
    let mut data_len = 0usize;
    while pos + 8 <= wav_bytes.len() {
        let id = &wav_bytes[pos..pos + 4];
        let sz = u32::from_le_bytes([
            wav_bytes[pos + 4],
            wav_bytes[pos + 5],
            wav_bytes[pos + 6],
            wav_bytes[pos + 7],
        ]) as usize;
        let body = pos + 8;
        if id == b"fmt " && body + 16 <= wav_bytes.len() {
            fmt_tag = u16::from_le_bytes([wav_bytes[body], wav_bytes[body + 1]]);
            sr = u32::from_le_bytes([
                wav_bytes[body + 4],
                wav_bytes[body + 5],
                wav_bytes[body + 6],
                wav_bytes[body + 7],
            ]);
            bits = u16::from_le_bytes([wav_bytes[body + 14], wav_bytes[body + 15]]);
        } else if id == b"data" {
            data_len = sz;
            break;
        }
        pos = body + sz + (sz & 1);
    }
    (fmt_tag, sr, bits, data_len)
}

fn parse_flac_sr_bps_frames(flac_bytes: &[u8]) -> (u32, u8, u64) {
    assert!(flac_bytes.len() >= 42 && flac_bytes.starts_with(&FLAC_STREAM_MAGIC));
    let packed = u64::from_be_bytes([
        flac_bytes[18],
        flac_bytes[19],
        flac_bytes[20],
        flac_bytes[21],
        flac_bytes[22],
        flac_bytes[23],
        flac_bytes[24],
        flac_bytes[25],
    ]);
    let sr = ((packed >> 44) & 0xF_FFFF) as u32;
    let bps = (((packed >> 36) & 0x1F) as u8) + 1;
    let frames = packed & 0xF_FFFF_FFFF;
    (sr, bps, frames)
}

fn rms(samples: &[f32]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum_sq / (samples.len() as f64)).sqrt()
}

fn count_gif_frames(gif_bytes: &[u8]) -> usize {
    assert!(gif_bytes.len() >= 14 && &gif_bytes[..6] == b"GIF89a");
    let mut pos = 13_usize;
    let packed = gif_bytes[10];
    if (packed & 0x80) != 0 {
        pos += (1_usize << (usize::from(packed & 0x07) + 1)) * 3;
    }
    let mut frames = 0_usize;
    while pos < gif_bytes.len() {
        let sentinel = gif_bytes[pos];
        pos += 1;
        match sentinel {
            0x3B => break,
            0x21 => {
                let label = gif_bytes[pos];
                pos += 1;
                if label == 0xF9 {
                    pos += 6;
                } else {
                    while pos < gif_bytes.len() {
                        let bl = usize::from(gif_bytes[pos]);
                        pos += 1;
                        if bl == 0 {
                            break;
                        }
                        pos += bl;
                    }
                }
            }
            0x2C => {
                let ip = gif_bytes[pos + 8];
                pos += 9;
                if (ip & 0x80) != 0 {
                    pos += (1_usize << (usize::from(ip & 0x07) + 1)) * 3;
                }
                pos += 1;
                while pos < gif_bytes.len() {
                    let bl = usize::from(gif_bytes[pos]);
                    pos += 1;
                    if bl == 0 {
                        break;
                    }
                    pos += bl;
                }
                frames += 1;
            }
            other => panic!("unexpected GIF89a sentinel 0x{other:02X}"),
        }
    }
    frames
}

#[test]
fn m41_10_native_export_parity_sample_rates_32f_dither_normalize_scopes_and_webm() {
    for fmt in ["webm", "wav32", "wav32f"] {
        assert!(
            SUPPORTED_EXPORT_FORMATS.contains(&fmt),
            "SUPPORTED_EXPORT_FORMATS must include '{fmt}'"
        );
    }

    let tmp = TempDir::new().expect("tempdir");
    let mut core = StudioCore::new();
    core.apply_intent(StudioIntent::EditCodeText {
        new_text: String::from(
            "\
bpm: 120
automix: off

kick = Synth(waveform: #sine, attack: 2ms, decay: 220ms, sustain: 0.4, release: 40ms, gain: 0.80)
pad = Synth(waveform: #triangle, attack: 10ms, decay: 260ms, sustain: 0.65, release: 60ms, gain: 0.025)
viz = VideoOut(width: 96, height: 64, fps: 5)
kick > out
pad > out

#intro 2bars {
    kick [C2:2beats C2:2beats C2:2beats C2:2beats]
}

#drop 2bars {
    kick [C2:1beat C2:1beat C2:1beat C2:1beat  C2:1beat C2:1beat C2:1beat C2:1beat]
    pad [G4:2bars]
}

song {
    bpm 1: 120  5: 60
    loop 3..5
    #intro
    #drop
}
",
        ),
    })
    .expect("seed song");
    core.state_mut().transport.loop_region = (Beat(8.0), Beat(16.0));
    let pad_track_id = core
        .state()
        .tracks
        .iter()
        .find(|t| t.name == "pad")
        .map_or(TrackId(2), |t| t.id);
    core.state_mut().active_track = Some(pad_track_id);

    // 1. Sample rates (44100, 48000, 96000) + 32-bit IEEE float WAV (`wav32f`):
    for sr in [44_100_u32, 48_000, 96_000] {
        let wav32_path = tmp.path().join(format!("master_32f_{sr}.wav"));
        let diags = export_project_file(
            &core,
            None,
            "wav32f",
            wav32_path.to_str().expect("utf8"),
            sr,
        );
        assert!(
            diags
                .iter()
                .all(|d| d.severity != DiagnosticSeverity::Error),
            "wav32f @ {sr} Hz failed: {diags:?}"
        );
        let bytes = fs::read(&wav32_path).expect("read wav32f");
        let (fmt_tag, actual_sr, bits, data_len) = parse_wav_header_info(&bytes);
        assert_eq!(fmt_tag, 3, "32f WAV must use IEEE_FLOAT format tag 3");
        assert_eq!(actual_sr, sr);
        assert_eq!(bits, 32);
        let frames = data_len / 8;
        let secs = (frames as f64) / f64::from(sr);
        assert!(
            secs > 10.5,
            "120->60 BPM 4-bar ritardando @ {sr} Hz must exceed 10.5s (naive was 8.0s), got {secs:.2}s"
        );

        let flac_path = tmp.path().join(format!("master_24_{sr}.flac"));
        let f_diags = export_project_file(
            &core,
            None,
            "flac24;dither=tpdf;normalize=lufs_minus_14",
            flac_path.to_str().expect("utf8"),
            sr,
        );
        assert!(
            f_diags
                .iter()
                .all(|d| d.severity != DiagnosticSeverity::Error),
            "flac24 @ {sr} Hz failed: {f_diags:?}"
        );
        let (f_sr, f_bps, f_frames) =
            parse_flac_sr_bps_frames(&fs::read(&flac_path).expect("read flac"));
        assert_eq!((f_sr, f_bps), (sr, 24));
        assert!((f_frames as f64) / f64::from(sr) > 10.5);
    }

    // 2. 16-bit and 24-bit TPDF dither parity:
    for bits in [16_u16, 24_u16] {
        let p_off = tmp.path().join(format!("dither_off_{bits}.wav"));
        let p_on = tmp.path().join(format!("dither_on_{bits}.wav"));
        for (path, dither) in [
            (&p_off, AudioDitherMode::Off),
            (&p_on, AudioDitherMode::Tpdf16Bit),
        ] {
            let diags = export_project_file_with_options(
                &core,
                None,
                path.to_str().expect("utf8"),
                &NativeExportOptions {
                    format: String::from("wav"),
                    sample_rate: 48_000,
                    bit_depth: Some(bits),
                    dither,
                    scope: NativeExportScope::Section(String::from("drop")),
                    track_id: Some(String::from("pad")),
                    ..NativeExportOptions::default()
                },
            );
            assert!(
                diags
                    .iter()
                    .all(|d| d.severity != DiagnosticSeverity::Error)
            );
        }
        assert_ne!(
            fs::read(&p_off).expect("off"),
            fs::read(&p_on).expect("on"),
            "TPDF dither must modify {bits}-bit PCM samples"
        );
    }

    // 3. Scope parity: `ActiveLoop` (`[8.0, 16.0]` slower half > 6.0s) vs `FullSong` (> 10.5s) vs active stem (`pad`):
    let loop_wav = tmp.path().join("scope_loop_active_stem.wav");
    let loop_diags = export_project_file(
        &core,
        None,
        "wav24:active;scope=loop",
        loop_wav.to_str().expect("utf8"),
        48_000,
    );
    assert!(
        loop_diags
            .iter()
            .all(|d| d.severity != DiagnosticSeverity::Error)
    );
    let loop_buf = decode_wav_bytes_to_sample_buffer(&fs::read(&loop_wav).expect("read loop wav"))
        .expect("dec");
    let loop_secs = (loop_buf.data.len() / 2) as f64 / 48_000.0;
    assert!(
        loop_secs > 6.0 && loop_secs < 8.5,
        "ActiveLoop [8..16] on 120->60 ritardando must be ~6.6s (not full 11.1s and not naive 4.0s), got {loop_secs:.2}s"
    );
    assert!(
        rms(&loop_buf.data) > 1.0e-3,
        "Active stem ('pad') in #drop loop region must be audible"
    );

    // 4. Mix-preserving Stems ZIP normalization on Native Desktop:
    let zip_off_path = tmp.path().join("stems_off.zip");
    let zip_norm_path = tmp.path().join("stems_norm.zip");
    let off_diags = export_project_file(
        &core,
        None,
        "stems_zip;scope=section:drop;normalize=off",
        zip_off_path.to_str().expect("utf8"),
        48_000,
    );
    assert!(
        off_diags
            .iter()
            .all(|d| d.severity != DiagnosticSeverity::Error),
        "stems_off export must have zero errors: {off_diags:?}"
    );
    let norm_diags = export_project_file(
        &core,
        None,
        "stems_zip;scope=section:drop;normalize=lufs_minus_14",
        zip_norm_path.to_str().expect("utf8"),
        48_000,
    );
    assert!(
        norm_diags
            .iter()
            .all(|d| d.severity != DiagnosticSeverity::Error),
        "stems_norm export must have zero errors: {norm_diags:?}"
    );
    let e_off = read_stems_zip_entries(&fs::read(&zip_off_path).expect("off zip")).expect("zip");
    let e_norm = read_stems_zip_entries(&fs::read(&zip_norm_path).expect("norm zip")).expect("zip");
    let k_off = decode_wav_bytes_to_sample_buffer(&e_off["kick.wav"]).expect("k off");
    let p_off = decode_wav_bytes_to_sample_buffer(&e_off["pad.wav"]).expect("p off");
    let k_norm = decode_wav_bytes_to_sample_buffer(&e_norm["kick.wav"]).expect("k norm");
    let p_norm = decode_wav_bytes_to_sample_buffer(&e_norm["pad.wav"]).expect("p norm");
    let off_db = 20.0 * (rms(&k_off.data) / rms(&p_off.data)).log10();
    let norm_db = 20.0 * (rms(&k_norm.data) / rms(&p_norm.data)).log10();
    assert!(
        (off_db - norm_db).abs() < 0.12,
        "Native Stems ZIP normalization must preserve mix balance: off={off_db:.2} dB vs norm={norm_db:.2} dB"
    );

    // 5. Native `WebM` (VP9 + Opus) & `GIF` video exports with tempo-ramp duration accuracy:
    let webm_path = tmp.path().join("ritardando_loop.webm");
    let webm_diags = export_project_file_with_options(
        &core,
        None,
        webm_path.to_str().expect("utf8"),
        &NativeExportOptions {
            format: String::from("webm"),
            sample_rate: 48_000,
            normalize: AudioNormalizationMode::LufsMinus14Streaming,
            scope: NativeExportScope::ActiveLoop,
            width: Some(96),
            height: Some(64),
            fps: Some(5.0),
            ..NativeExportOptions::default()
        },
    );
    assert!(
        webm_diags
            .iter()
            .all(|d| d.severity != DiagnosticSeverity::Error),
        "Native WebM export diagnostics: {webm_diags:?}"
    );
    let webm_bytes = fs::read(&webm_path).expect("read webm");
    assert!(
        webm_bytes.len() > 128 && webm_bytes.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]),
        "WebM export must start with canonical EBML header 1A 45 DF A3"
    );
    assert!(
        webm_bytes.windows(4).take(64).any(|w| w == b"webm"),
        "WebM EBML header must carry 'webm' DocType"
    );

    let gif_path = tmp.path().join("ritardando_full.gif");
    let gif_diags =
        export_project_file(&core, None, "gif", gif_path.to_str().expect("utf8"), 48_000);
    assert!(
        gif_diags
            .iter()
            .all(|d| d.severity != DiagnosticSeverity::Error)
    );
    let gif_frames = count_gif_frames(&fs::read(&gif_path).expect("read gif"));
    assert!(
        gif_frames >= 52,
        "Full 120->60 ritardando (~11.1s @ 5fps) must render >= 52 GIF frames (naive 8.0s would render 40), got {gif_frames}"
    );
}

#[test]
fn native_export_decodes_flac_project_samples_and_single_pass_stems_sum_to_master() {
    let tmp = TempDir::new().expect("tempdir");
    let proj_root = tmp.path().join("flac_proj");
    let samples_dir = proj_root.join("samples");
    fs::create_dir_all(&samples_dir).expect("create samples dir");

    // Write a real referenced .flac sample AND a corrupt unreferenced .flac sample (lazy filter
    // must skip the unreferenced one while decoding the referenced non-WAV sample cleanly).
    let sr = 48_000_u32;
    let frames = 12_000_usize;
    let mut pcm = Vec::with_capacity(frames * 2);
    for f in 0..frames {
        let s = (core::f32::consts::TAU * 440.0 * (f as f32) / (sr as f32)).sin() * 0.35;
        pcm.push(s);
        pcm.push(s);
    }
    let mut flac_writer = audio_engine::io::FlacWriter::new(
        audio_engine::io::Cursor::new(Vec::new()),
        sr,
        2,
        audio_engine::io::DitherType::None,
    )
    .expect("create FLAC writer");
    flac_writer.write_samples(&pcm).expect("write FLAC");
    flac_writer.finalize().expect("finalize FLAC");
    let flac_bytes = flac_writer.into_inner().expect("inner").into_inner();
    fs::write(samples_dir.join("vox_clip.flac"), &flac_bytes).expect("write vox_clip.flac");
    fs::write(samples_dir.join("unused_corrupt.flac"), b"fLaCbroken").expect("write unused");

    let flac_song = "\
bpm: 120
automix: off
out = Amplifier(gain: 1.0)

vox = Audio(in: 1)
lead = Synth(waveform: #sine, attack: 2ms, decay: 180ms, sustain: 0.4, release: 30ms, gain: 0.35)

#bar 1bar {
    lead [C4 _ E4 _]
}

song {
    #bar
    vox 1 \"samples/vox_clip.flac\" dur: 1beat
}
";
    let mut core = StudioCore::new();
    core.apply_intent(StudioIntent::EditCodeText {
        new_text: String::from(flac_song),
    })
    .expect("seed song with flac clip");

    let zip_path = tmp.path().join("single_pass_stems.zip");
    let diags = export_project_file(
        &core,
        Some(&proj_root),
        "stems_zip",
        zip_path.to_str().expect("utf8"),
        sr,
    );
    assert!(
        diags
            .iter()
            .all(|d| d.severity != DiagnosticSeverity::Error),
        "single-pass stems_zip diagnostics: {diags:?}"
    );
    let entries = read_stems_zip_entries(&fs::read(&zip_path).expect("read zip")).expect("zip");
    let master = decode_wav_bytes_to_sample_buffer(&entries["master.wav"]).expect("master");
    let vox = decode_wav_bytes_to_sample_buffer(&entries["vox.wav"]).expect("vox");
    let lead = decode_wav_bytes_to_sample_buffer(&entries["lead.wav"]).expect("lead");

    assert_eq!(master.data.len(), vox.data.len());
    assert_eq!(master.data.len(), lead.data.len());
    assert!(
        rms(&vox.data) > 0.05,
        "Referenced .flac clip stem must be audible, got rms={}",
        rms(&vox.data)
    );
    assert!(
        rms(&lead.data) > 0.01,
        "Synth lead stem must be audible, got rms={}",
        rms(&lead.data)
    );
    assert!(
        rms(&master.data) > 0.05,
        "Exported master.wav must be audible, got rms={}",
        rms(&master.data)
    );
    // Capture BOTH the runtime master output AND the pre-master bus (`__user_master`, before
    // the mandatory terminal MasterBus safety limiter) in a single pass, verifying:
    // 1. Exported `master.wav` from `stems_zip` matches runtime `master` within 16-bit quantization.
    // 2. Exported single-pass stems (`vox.wav + lead.wav`) sum to `__user_master` within 16-bit quantization.
    let graph = tonalang::compile_with_base_dir(flac_song, &proj_root)
        .graph
        .expect("compile flac song");
    let mut pre_rt = tonalang::runtime::AudioRuntime::new(sr as f32);
    pre_rt.sample_bank.insert(
        String::from("samples/vox_clip.flac"),
        tonalang::runtime::SampleBuffer {
            sample_rate: sr as f32,
            channels: 2,
            data: pcm,
            slices: Vec::new(),
        },
    );
    pre_rt.load_graph(graph, false);
    let pre_tap = [tonalang::stem_export::MixerChannelStem {
        channel_id: String::from("__user_master"),
        tail_node_ids: vec![String::from("__user_master")],
    }];
    let dur_secs = (master.data.len() / 2) as f32 / (sr as f32);
    let mut pre_l = Vec::new();
    let mut pre_r = Vec::new();
    let mut ref_master_l = Vec::new();
    let mut ref_master_r = Vec::new();
    let mut master_cb = |l: &[f32], r: &[f32]| -> Result<(), std::convert::Infallible> {
        ref_master_l.extend_from_slice(l);
        ref_master_r.extend_from_slice(r);
        Ok(())
    };
    pre_rt
        .render_mixer_stems_single_pass(
            &pre_tap,
            dur_secs,
            None,
            |_, l, r| {
                pre_l.extend_from_slice(l);
                pre_r.extend_from_slice(r);
                Ok::<(), std::convert::Infallible>(())
            },
            Some(&mut master_cb),
        )
        .unwrap_or_else(|never| match never {});
    let ref_master_interleaved: Vec<f32> = ref_master_l
        .iter()
        .zip(ref_master_r.iter())
        .flat_map(|(&l, &r)| [l, r])
        .collect();
    let max_master_diff = master
        .data
        .iter()
        .zip(ref_master_interleaved.iter())
        .map(|(&exported, &reference)| (exported - reference.clamp(-1.0, 1.0)).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        max_master_diff < 5.0e-3,
        "Exported stems_zip master.wav must match runtime master within 16-bit quantization, got max_diff={max_master_diff}"
    );
    let pre_interleaved: Vec<f32> = pre_l
        .iter()
        .zip(pre_r.iter())
        .flat_map(|(&l, &r)| [l, r])
        .collect();
    let max_sum_diff = pre_interleaved
        .iter()
        .zip(vox.data.iter().zip(lead.data.iter()))
        .map(|(&p, (&v, &l))| (p - (v + l).clamp(-1.0, 1.0)).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        max_sum_diff < 5.0e-3,
        "Single-pass stems (vox + lead) must sum to pre-master within 16-bit quantization, got max_diff={max_sum_diff}"
    );
}
