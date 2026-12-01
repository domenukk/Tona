//! Integration tests for Wave 1 Track 1B:
//! - Anti-aliased `StreamingLinearResampler` (O(1) circular ring, downsampling cutoff scaling, EOF flush)
//! - `WavWriter` streaming throughput + Float32 `fact` chunk
//! - End-to-end AIFF export via `OfflineRenderContext`
//! - Compressed Ogg-FLAC export (`flacenc` + `ogg`) at arbitrary rates & mono/stereo
//! - `input_capture::decode_wav_pcm` 32-bit int vs float & symmetric i16/i24 scaling
//! - `dsp::simd::convert` SIMD PCM conversions & stereo interleave/deinterleave parity

#![cfg(feature = "std")]

use tonband::{
    buffer_pool::AudioBufferPool,
    commands::AudioCommand,
    dsp::simd::{
        F32_FROM_I8, F32_FROM_I16, F32_FROM_I24, F32_FROM_I32, F32_TO_I8, F32_TO_I16, F32_TO_I24,
        F32_TO_I32_SAFE, convert_f32_to_i16, convert_f32_to_i24_in_i32, convert_f32_to_i24_packed,
        convert_f32_to_i32, convert_i16_to_f32, convert_i24_in_i32_to_f32,
        convert_i24_packed_to_f32, convert_i32_to_f32, deinterleave_stereo, interleave_stereo,
    },
    engine::input_capture::decode_wav_pcm,
    graph::NodeId,
    io::{
        AudioFileReader, AudioIoError, AudioSeek, AudioWrite, BitDepth, Cursor, DitherType,
        ExportFormat, ExportOptions, OggWriter, SeekFrom, WavReader, WavWriter,
    },
    offline_renderer::OfflineRenderContext,
    resample::{StreamingLinearResampler, offline_resample, offline_resample_interleaved},
};

const PARITY_LENGTHS: [usize; 9] = [0, 1, 3, 7, 8, 15, 16, 33, 257];

fn rms(samples: &[f32]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum_sq / (samples.len() as f64)).sqrt()
}

fn generate_sine(freq_hz: f64, sample_rate: f64, frames: usize, amplitude: f32) -> Vec<f32> {
    (0..frames)
        .map(|i| {
            let phase = 2.0 * core::f64::consts::PI * freq_hz * (i as f64) / sample_rate;
            (phase.sin() as f32) * amplitude
        })
        .collect()
}

fn build_raw_wav(
    audio_format: u16,
    channels: u16,
    sample_rate: u32,
    bits_per_sample: u16,
    payload: &[u8],
) -> Vec<u8> {
    let block_align = channels * (bits_per_sample / 8);
    let byte_rate = sample_rate * u32::from(block_align);
    let data_len = payload.len() as u32;
    let riff_size = 36 + data_len;

    let mut wav = Vec::with_capacity(44 + payload.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&riff_size.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&audio_format.to_le_bytes());
    wav.extend_from_slice(&channels.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&block_align.to_le_bytes());
    wav.extend_from_slice(&bits_per_sample.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    wav.extend_from_slice(payload);
    wav
}

// ---------------------------------------------------------------------------
// 1. StreamingLinearResampler: anti-aliasing, exact length, phase & EOF flush
// ---------------------------------------------------------------------------

#[test]
fn resampler_downsampling_suppresses_30khz_alias_by_over_45db() {
    const SRC_RATE: f64 = 96_000.0;
    const DST_RATE: f64 = 44_100.0;
    const ALIAS_TONE_HZ: f64 = 30_000.0;
    const INPUT_FRAMES: usize = 9_600; // 100 ms

    let input = generate_sine(ALIAS_TONE_HZ, SRC_RATE, INPUT_FRAMES, 1.0);
    let in_rms = rms(&input);

    // Offline API (uses StreamingLinearResampler + flush + latency compensation).
    let offline_out = offline_resample(&input, SRC_RATE as f32, DST_RATE as f32);
    let expected_frames = ((INPUT_FRAMES as f64) * DST_RATE / SRC_RATE).round() as usize;
    assert_eq!(
        offline_out.len(),
        expected_frames,
        "offline_resample must produce exact expected length"
    );

    // Measure steady-state interior (skipping 64-frame edge transients).
    let steady_offline = &offline_out[64..offline_out.len() - 64];
    let offline_rms = rms(steady_offline);
    let offline_attenuation_db = 20.0 * (offline_rms / in_rms).max(1e-12).log10();
    assert!(
        offline_attenuation_db <= -45.0,
        "30 kHz tone at 96 kHz -> 44.1 kHz aliased too strongly in offline_resample: {offline_attenuation_db:.2} dB (expected <= -45 dB)"
    );

    // Streaming chunked API with explicit flush().
    let mut resampler = StreamingLinearResampler::new(SRC_RATE, DST_RATE, 1);
    let latency = resampler.latency_samples();
    let mut streamed = Vec::new();
    let mut scratch = vec![0.0_f32; 256];
    for chunk in input.chunks(137) {
        let mut offset = 0;
        while offset < chunk.len() {
            let (consumed, produced) = resampler.process(&chunk[offset..], &mut scratch);
            streamed.extend_from_slice(&scratch[..produced]);
            assert!(consumed > 0 || produced > 0);
            offset += consumed;
        }
    }
    let flushed = resampler.flush(&mut streamed);
    assert!(flushed > 0, "flush() must emit filter tail frames");

    let aligned = &streamed[latency..latency + expected_frames];
    let streamed_rms = rms(&aligned[64..aligned.len() - 64]);
    let streamed_attenuation_db = 20.0 * (streamed_rms / in_rms).max(1e-12).log10();
    assert!(
        streamed_attenuation_db <= -45.0,
        "30 kHz tone aliased too strongly in streaming process()+flush(): {streamed_attenuation_db:.2} dB (expected <= -45 dB)"
    );
}

#[test]
fn resampler_48k_to_44100_passband_gain_exact_length_and_tail_continuity() {
    const SRC_RATE: f64 = 48_000.0;
    const DST_RATE: f64 = 44_100.0;
    const TONE_HZ: f64 = 1_000.0;
    const INPUT_FRAMES: usize = 4_800; // 100 ms -> exact 4,410 frames at 44.1 kHz

    let input = generate_sine(TONE_HZ, SRC_RATE, INPUT_FRAMES, 0.8);
    let expected_frames = ((INPUT_FRAMES as f64) * DST_RATE / SRC_RATE).round() as usize;
    assert_eq!(expected_frames, 4_410);

    let out = offline_resample(&input, SRC_RATE as f32, DST_RATE as f32);
    assert_eq!(
        out.len(),
        expected_frames,
        "48 kHz -> 44.1 kHz resampled length must equal exact expected frame count"
    );

    // Passband gain within 0.1 dB across steady-state window.
    let in_rms = rms(&input[128..input.len() - 128]);
    let out_rms = rms(&out[128..out.len() - 128]);
    let gain_db = 20.0 * (out_rms / in_rms).log10();
    assert!(
        gain_db.abs() <= 0.1,
        "1 kHz passband gain drifted by {gain_db:.4} dB (expected within ±0.1 dB)"
    );

    // Verify tail energy was flushed (without flush, the final ~29 frames would be dropped/zeroed).
    let tail_window = &out[out.len() - 44..out.len() - 4];
    let tail_rms = rms(tail_window);
    assert!(
        tail_rms > 0.35,
        "Tail window RMS ({tail_rms:.4}) too low — EOF flush missing or truncated"
    );

    // Verify streaming chunked process() + flush() matches offline_resample bit-for-bit.
    let mut resampler = StreamingLinearResampler::new(SRC_RATE, DST_RATE, 1);
    let latency = resampler.latency_samples();
    let mut streamed = Vec::new();
    let mut scratch = vec![0.0_f32; 97];
    for chunk in input.chunks(113) {
        let mut offset = 0;
        while offset < chunk.len() {
            let (consumed, produced) = resampler.process(&chunk[offset..], &mut scratch);
            streamed.extend_from_slice(&scratch[..produced]);
            assert!(consumed > 0 || produced > 0);
            offset += consumed;
        }
    }
    let flushed_frames = resampler.flush(&mut streamed);
    assert!(flushed_frames >= latency.saturating_sub(2));
    assert!(streamed.len() >= latency + expected_frames);
    let streamed_aligned = &streamed[latency..latency + expected_frames];
    for (i, (&a, &b)) in out.iter().zip(streamed_aligned.iter()).enumerate() {
        assert!(
            (a - b).abs() < 1e-6,
            "Streaming vs offline mismatch at sample {i}: {a} vs {b}"
        );
    }

    // Verify stereo interleaved resampling preserves channel independence and exact length.
    let mut stereo_in = Vec::with_capacity(INPUT_FRAMES * 2);
    for &s in &input {
        stereo_in.push(s);
        stereo_in.push(-0.5 * s);
    }
    let stereo_out = offline_resample_interleaved(&stereo_in, SRC_RATE, DST_RATE, 2);
    assert_eq!(stereo_out.len(), expected_frames * 2);
    for i in 128..expected_frames - 128 {
        let l = stereo_out[i * 2];
        let r = stereo_out[i * 2 + 1];
        assert!(
            (r + 0.5 * l).abs() < 1e-4,
            "Stereo crosstalk at frame {i}: L={l}, R={r}"
        );
    }
}

// ---------------------------------------------------------------------------
// 2. WavWriter Float32 `fact` chunk & zero-seek streaming writes
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct SeekCountingCursor {
    inner: Cursor<Vec<u8>>,
    seek_count: usize,
}

impl SeekCountingCursor {
    const fn new() -> Self {
        Self {
            inner: Cursor::new(Vec::new()),
            seek_count: 0,
        }
    }
}

impl AudioWrite for SeekCountingCursor {
    fn write(&mut self, buf: &[u8]) -> Result<usize, AudioIoError> {
        self.inner.write(buf)
    }
    fn flush(&mut self) -> Result<(), AudioIoError> {
        self.inner.flush()
    }
}

impl AudioSeek for SeekCountingCursor {
    fn seek(&mut self, pos: SeekFrom) -> Result<u64, AudioIoError> {
        self.seek_count += 1;
        self.inner.seek(pos)
    }
}

#[test]
fn wav_writer_float32_emits_fact_chunk_and_avoids_per_block_seeks() {
    const SAMPLE_RATE: u32 = 48_000;
    const CHANNELS: u16 = 2;
    const TOTAL_FRAMES: usize = 300;

    let samples: Vec<f32> = (0..TOTAL_FRAMES * usize::from(CHANNELS))
        .map(|i| ((i as f32) * 0.037).sin() * 0.85)
        .collect();

    let mut writer = WavWriter::new(
        SeekCountingCursor::new(),
        SAMPLE_RATE,
        CHANNELS,
        DitherType::None,
        BitDepth::Float32,
    )
    .expect("construct Float32 WavWriter");

    // Write across multiple odd-sized streaming blocks.
    for block in samples.chunks(74) {
        writer.write_samples(block).expect("write Float32 block");
    }

    // Verify ZERO seeks happened during all write_samples() calls.
    let mut writer_after_finalize = writer;
    let seeks_before_finalize = {
        // Call finalize once, then check idempotency with a second finalize().
        writer_after_finalize.finalize().expect("first finalize()");
        writer_after_finalize
            .finalize()
            .expect("idempotent second finalize()");
        writer_after_finalize.into_inner()
    };
    // Each finalize() seeks Start(0) and End(0) = 2 seeks; two finalize() calls = 4 seeks total
    // (if write_samples had called finalize()+seek per block on 9 blocks, seek_count would be >= 22!).
    assert_eq!(
        seeks_before_finalize.seek_count, 4,
        "write_samples must not seek/rewrite header per block; expected 4 seeks from 2 finalize() calls, got {}",
        seeks_before_finalize.seek_count
    );

    let bytes = seeks_before_finalize.inner.into_inner();
    assert_eq!(&bytes[0..4], b"RIFF");
    assert_eq!(&bytes[8..12], b"WAVE");
    assert_eq!(&bytes[12..16], b"fmt ");
    assert_eq!(u16::from_le_bytes([bytes[20], bytes[21]]), 3); // IEEE Float

    // Verify 12-byte RIFF `fact` chunk immediately before `data`.
    assert_eq!(
        &bytes[36..40],
        b"fact",
        "Float32 WAV must contain `fact` chunk"
    );
    let fact_size = u32::from_le_bytes([bytes[40], bytes[41], bytes[42], bytes[43]]);
    assert_eq!(fact_size, 4, "`fact` chunk payload size must be 4 bytes");
    let dw_sample_length = u32::from_le_bytes([bytes[44], bytes[45], bytes[46], bytes[47]]);
    assert_eq!(
        dw_sample_length, TOTAL_FRAMES as u32,
        "`fact` dwSampleLength must equal exact frame count"
    );

    assert_eq!(&bytes[48..52], b"data");
    let data_bytes = (samples.len() * 4) as u32;
    assert_eq!(
        u32::from_le_bytes([bytes[52], bytes[53], bytes[54], bytes[55]]),
        data_bytes
    );
    assert_eq!(
        u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]),
        48 + data_bytes
    );

    // Round-trip decode via WavReader.
    let reader = WavReader::from_bytes(&bytes).expect("WavReader decode Float32 with fact chunk");
    assert_eq!(reader.sample_rate, SAMPLE_RATE);
    assert_eq!(reader.channels, CHANNELS);
    assert_eq!(reader.read_samples(), samples);

    // Round-trip decode via input_capture::decode_wav_pcm (must skip `fact` chunk).
    let (ic_samples, ic_sr, ic_ch) =
        decode_wav_pcm(&bytes).expect("decode_wav_pcm must parse Float32 WAV with fact chunk");
    assert_eq!(ic_sr, SAMPLE_RATE);
    assert_eq!(ic_ch, CHANNELS);
    assert_eq!(ic_samples, samples);

    // Round-trip decode via Symphonia AudioFileReader.
    #[cfg(feature = "symphonia")]
    {
        let sym = AudioFileReader::from_bytes(&bytes, Some("wav"))
            .expect("Symphonia decode Float32 WAV with fact chunk");
        assert_eq!(sym.sample_rate, SAMPLE_RATE);
        assert_eq!(sym.channels, CHANNELS);
        assert_eq!(sym.data, samples);
    }
}

// ---------------------------------------------------------------------------
// 3. AIFF export end-to-end via OfflineRenderContext
// ---------------------------------------------------------------------------

#[cfg(feature = "all_modules")]
#[test]
fn offline_renderer_exports_valid_aiff_pcm16_and_pcm24_with_resampling() {
    for &(bit_depth, target_sr) in &[(BitDepth::Pcm16, None), (BitDepth::Pcm24, Some(44_100u32))] {
        let mut ctx = OfflineRenderContext::new(48_000.0, 2);
        let osc_id = NodeId::new();
        let out_id = NodeId::new();
        let osc = tonband::modules::oscillator::OscillatorNode::default();
        let out_node = tonband::modules::output::OutputNode::default();
        ctx.state
            .handle_command(AudioCommand::SpawnNode(osc_id, Box::new(osc)));
        ctx.state
            .handle_command(AudioCommand::SpawnNode(out_id, Box::new(out_node)));
        ctx.state.handle_command(AudioCommand::UpdateTopology {
            modulations: Vec::new(),
            wires: vec![tonband::commands::RenderWire {
                source: osc_id,
                source_port: 0,
                target: out_id,
                target_port: 0,
                feedback: false,
            }],
            execution_order: vec![
                vec![tonband::graph::ExecutionUnit::Node(osc_id)],
                vec![tonband::graph::ExecutionUnit::Node(out_id)],
            ],
            definitions: Vec::new(),
        });
        ctx.state
            .handle_command(AudioCommand::SetMasterOutput(Some(out_id)));
        ctx.state.handle_command(AudioCommand::ForceRebuild);

        let options = ExportOptions {
            format: ExportFormat::Aiff,
            bit_depth,
            dither_type: DitherType::None,
            tail_length_seconds: 0.0,
            start_seconds: 0.0,
            sample_rate: target_sr,
        };

        let shared = SharedCursor::new();
        ctx.render_to_writer_with_progress(shared.clone(), 0.1, options, |_p| {})
            .expect("OfflineRenderContext AIFF export must succeed");

        let bytes = shared.snapshot_bytes();
        assert!(
            bytes.len() > 54,
            "AIFF output must include header and SSND payload"
        );
        assert_eq!(&bytes[0..4], b"FORM");
        assert_eq!(&bytes[8..12], b"AIFF");
        assert_eq!(&bytes[12..16], b"COMM");
        assert_eq!(&bytes[38..42], b"SSND");

        let expected_sr = target_sr.unwrap_or(48_000);
        let expected_frames =
            ((0.1 * 48_000.0_f64).ceil() * f64::from(expected_sr) / 48_000.0).round() as u32;
        let comm_channels = i16::from_be_bytes([bytes[20], bytes[21]]);
        let comm_frames = u32::from_be_bytes([bytes[22], bytes[23], bytes[24], bytes[25]]);
        let comm_bits = i16::from_be_bytes([bytes[26], bytes[27]]);

        assert_eq!(comm_channels, 2);
        assert_eq!(comm_frames, expected_frames);
        assert_eq!(
            comm_bits,
            match bit_depth {
                BitDepth::Pcm16 => 16,
                BitDepth::Pcm24 => 24,
                BitDepth::Float32 => 32,
            }
        );

        #[cfg(feature = "symphonia")]
        {
            let decoded = AudioFileReader::from_bytes(&bytes, Some("aiff"))
                .expect("Symphonia must decode exported AIFF");
            assert_eq!(decoded.sample_rate, expected_sr);
            assert_eq!(decoded.channels, 2);
            assert_eq!(decoded.data.len(), (expected_frames as usize) * 2);
            let out_rms = rms(&decoded.data);
            assert!(
                out_rms > 0.1,
                "Exported AIFF oscillator audio should have audible RMS, got {out_rms}"
            );
        }
    }
}

/// Local shared cursor wrapper implementing `AudioWrite` + `AudioSeek` so integration tests
/// can inspect bytes written by `OfflineRenderContext::render_to_writer_with_progress`.
#[derive(Debug, Clone)]
struct SharedCursor(std::sync::Arc<std::sync::Mutex<Cursor<Vec<u8>>>>);

impl SharedCursor {
    fn new() -> Self {
        Self(std::sync::Arc::new(std::sync::Mutex::new(Cursor::new(
            Vec::new(),
        ))))
    }

    fn snapshot_bytes(&self) -> Vec<u8> {
        self.0
            .lock()
            .expect("lock shared cursor")
            .clone()
            .into_inner()
    }
}

impl AudioWrite for SharedCursor {
    fn write(&mut self, buf: &[u8]) -> Result<usize, AudioIoError> {
        self.0.lock().expect("lock shared cursor").write(buf)
    }
    fn flush(&mut self) -> Result<(), AudioIoError> {
        self.0.lock().expect("lock shared cursor").flush()
    }
}

impl AudioSeek for SharedCursor {
    fn seek(&mut self, pos: SeekFrom) -> Result<u64, AudioIoError> {
        self.0.lock().expect("lock shared cursor").seek(pos)
    }
}

// ---------------------------------------------------------------------------
// 4. Ogg-FLAC export end-to-end (48 kHz stereo & 44.1 kHz mono + compression)
// ---------------------------------------------------------------------------

#[cfg(all(feature = "ogg", feature = "flacenc", feature = "symphonia"))]
#[test]
fn ogg_writer_exports_compressed_ogg_flac_at_48k_stereo_and_44100_mono() {
    let cases = [(48_000u32, 2u16, 8_192usize), (44_100u32, 1u16, 6_000usize)];

    for (sample_rate, channels, frames) in cases {
        let mono_l = generate_sine(440.0, f64::from(sample_rate), frames, 0.75);
        let mono_r = generate_sine(660.0, f64::from(sample_rate), frames, 0.65);

        let mut interleaved = Vec::with_capacity(frames * usize::from(channels));
        if channels == 1 {
            interleaved.extend_from_slice(&mono_l);
        } else {
            interleaved.resize(frames * 2, 0.0);
            interleave_stereo(&mono_l, &mono_r, &mut interleaved);
        }

        let mut writer = OggWriter::new(
            Cursor::new(Vec::new()),
            sample_rate,
            channels,
            DitherType::None,
        )
        .expect("OggWriter must accept 48k stereo and 44.1k mono");
        for chunk in interleaved.chunks(513) {
            writer.write_samples(chunk).expect("write Ogg chunk");
        }
        writer.finalize().expect("finalize Ogg-FLAC");
        let ogg_bytes = writer.into_inner().into_inner();

        assert_eq!(&ogg_bytes[0..4], b"OggS");
        assert!(
            ogg_bytes.windows(4).any(|w| w == b"FLAC"),
            "Ogg-FLAC identification packet missing `FLAC` signature"
        );
        assert!(
            ogg_bytes.windows(4).any(|w| w == b"fLaC"),
            "Ogg-FLAC identification packet missing `fLaC` native signature"
        );

        let raw_pcm_bytes = interleaved.len() * 2;
        assert!(
            ogg_bytes.len() < raw_pcm_bytes,
            "Compressed Ogg-FLAC ({} bytes) must be smaller than raw 16-bit PCM ({raw_pcm_bytes} bytes) for {sample_rate} Hz {channels}ch",
            ogg_bytes.len()
        );

        let decoded = AudioFileReader::from_bytes(&ogg_bytes, Some("ogg")).unwrap_or_else(|err| {
            let pages: Vec<usize> = ogg_bytes
                .windows(4)
                .enumerate()
                .filter_map(|(idx, w)| (w == b"OggS").then_some(idx))
                .collect();
            let header_hex: Vec<String> = ogg_bytes
                .iter()
                .take(90)
                .map(|b| format!("{b:02x}"))
                .collect();
            panic!(
                "Symphonia must decode Ogg-FLAC cleanly for sr={sample_rate} ch={channels} frames={frames} ogg_len={} pages={pages:?} head=[{}]: {err:?}",
                ogg_bytes.len(),
                header_hex.join(" ")
            )
        });
        assert_eq!(decoded.sample_rate, sample_rate);
        assert_eq!(decoded.channels, channels);
        assert_eq!(decoded.data.len(), interleaved.len());

        let in_rms = rms(&interleaved);
        let out_rms = rms(&decoded.data);
        assert!(
            (in_rms - out_rms).abs() < 1e-3,
            "RMS mismatch for {sample_rate} Hz {channels}ch: in={in_rms}, out={out_rms}"
        );
        for (i, (&want, &got)) in interleaved.iter().zip(decoded.data.iter()).enumerate() {
            assert!(
                (want - got).abs() < 2.0 / 32_767.0,
                "Sample {i} exceeded 16-bit quantization bound: want={want}, got={got}"
            );
        }
    }

    // Exercise OfflineRenderContext Ogg export at 48 kHz stereo.
    let shared = SharedCursor::new();
    let mut ctx = OfflineRenderContext::new(48_000.0, 2);
    ctx.render_to_writer_with_progress(
        shared.clone(),
        0.05,
        ExportOptions {
            format: ExportFormat::Ogg,
            bit_depth: BitDepth::Pcm16,
            dither_type: DitherType::None,
            tail_length_seconds: 0.0,
            start_seconds: 0.0,
            sample_rate: Some(48_000),
        },
        |_p| {},
    )
    .expect("OfflineRenderContext 48 kHz stereo Ogg export must succeed");
    let rendered_ogg = shared.snapshot_bytes();
    assert_eq!(&rendered_ogg[0..4], b"OggS");
}

// ---------------------------------------------------------------------------
// 5. input_capture::decode_wav_pcm: 32-bit int vs float & symmetric i16/i24
// ---------------------------------------------------------------------------

#[test]
fn input_capture_decode_wav_pcm_handles_i32_f32_and_symmetric_i16_i24() {
    // 5a. 32-bit signed integer PCM (audio_format == 1, bits == 32).
    let int32_samples: [i32; 5] = [i32::MIN, -1_073_741_824, 0, 1_073_741_824, i32::MAX];
    let mut int32_payload = Vec::with_capacity(int32_samples.len() * 4);
    for &s in &int32_samples {
        int32_payload.extend_from_slice(&s.to_le_bytes());
    }
    let wav_i32 = build_raw_wav(1, 1, 48_000, 32, &int32_payload);
    let (decoded_i32, sr, ch) = decode_wav_pcm(&wav_i32).expect("decode 32-bit int PCM WAV");
    assert_eq!(sr, 48_000);
    assert_eq!(ch, 1);
    assert_eq!(decoded_i32.len(), int32_samples.len());
    assert_eq!(decoded_i32[0], -1.0);
    assert_eq!(decoded_i32[1], -0.5);
    assert_eq!(decoded_i32[2], 0.0);
    assert_eq!(decoded_i32[3], 0.5);
    assert!((decoded_i32[4] - 1.0).abs() < 1e-6);

    // 5b. 32-bit IEEE float PCM (audio_format == 3, bits == 32).
    let f32_samples: [f32; 4] = [-1.0, -0.25, 0.375, 1.0];
    let mut f32_payload = Vec::with_capacity(f32_samples.len() * 4);
    for &s in &f32_samples {
        f32_payload.extend_from_slice(&s.to_le_bytes());
    }
    let wav_f32 = build_raw_wav(3, 2, 44_100, 32, &f32_payload);
    let (decoded_f32, sr, ch) = decode_wav_pcm(&wav_f32).expect("decode 32-bit float WAV");
    assert_eq!(sr, 44_100);
    assert_eq!(ch, 2);
    assert_eq!(decoded_f32, f32_samples);

    // 5c. 16-bit PCM symmetric scaling: i16::MIN must decode to exact -1.0 (never < -1.0).
    let int16_samples: [i16; 5] = [i16::MIN, -16_384, 0, 16_384, i16::MAX];
    let mut int16_payload = Vec::with_capacity(int16_samples.len() * 2);
    for &s in &int16_samples {
        int16_payload.extend_from_slice(&s.to_le_bytes());
    }
    let wav_i16 = build_raw_wav(1, 1, 44_100, 16, &int16_payload);
    let (decoded_i16, _, _) = decode_wav_pcm(&wav_i16).expect("decode 16-bit PCM WAV");
    assert_eq!(decoded_i16[0], -1.0, "i16::MIN must decode cleanly to -1.0");
    assert_eq!(decoded_i16[1], -0.5);
    assert_eq!(decoded_i16[2], 0.0);
    assert_eq!(decoded_i16[3], 0.5);
    assert!(decoded_i16[4] <= 1.0 && decoded_i16[4] > 0.9999);

    // 5d. 24-bit PCM symmetric scaling: -8_388_608 must decode to exact -1.0 (never < -1.0).
    let int24_samples: [i32; 3] = [-8_388_608, 0, 8_388_607];
    let mut int24_payload = Vec::with_capacity(int24_samples.len() * 3);
    for &s in &int24_samples {
        let le = s.to_le_bytes();
        int24_payload.extend_from_slice(&le[0..3]);
    }
    let wav_i24 = build_raw_wav(1, 1, 48_000, 24, &int24_payload);
    let (decoded_i24, _, _) = decode_wav_pcm(&wav_i24).expect("decode 24-bit PCM WAV");
    assert_eq!(decoded_i24[0], -1.0, "i24::MIN must decode cleanly to -1.0");
    assert_eq!(decoded_i24[1], 0.0);
    assert!(decoded_i24[2] <= 1.0 && decoded_i24[2] > 0.999_999);
}

// ---------------------------------------------------------------------------
// 6. SIMD PCM conversions & stereo interleave/deinterleave differential parity
// ---------------------------------------------------------------------------

const fn scalar_sanitize_unit(s: f32) -> f32 {
    if s.is_nan() { 0.0 } else { s.clamp(-1.0, 1.0) }
}

#[test]
fn simd_interleave_and_deinterleave_match_scalar_and_wired_buffers() {
    for &len in &PARITY_LENGTHS {
        let left: Vec<f32> = (0..len).map(|i| (i as f32) * 0.125 - 3.5).collect();
        let right: Vec<f32> = (0..len).map(|i| 4.25 - (i as f32) * 0.25).collect();

        let mut interleaved = vec![f32::NAN; len * 2];
        interleave_stereo(&left, &right, &mut interleaved);
        for i in 0..len {
            assert_eq!(
                interleaved[i * 2],
                left[i],
                "interleave L mismatch len={len} i={i}"
            );
            assert_eq!(
                interleaved[i * 2 + 1],
                right[i],
                "interleave R mismatch len={len} i={i}"
            );
        }

        // Verify AudioBufferPool::create_from_planar (wired to interleave_stereo) matches.
        let from_planar = AudioBufferPool::create_from_planar(&[left.clone(), right.clone()]);
        assert_eq!(from_planar.as_vec(), &interleaved);

        let mut out_l = vec![f32::NAN; len];
        let mut out_r = vec![f32::NAN; len];
        deinterleave_stereo(&interleaved, &mut out_l, &mut out_r);
        assert_eq!(out_l, left, "deinterleave L mismatch len={len}");
        assert_eq!(out_r, right, "deinterleave R mismatch len={len}");

        // Verify AudioBuffer::to_planar wired stereo SIMD path (both unit gain and scaled gain).
        if len > 0 {
            let mut pool = AudioBufferPool::new();
            let mut ab = pool.get_audio_buffer(len, 2);
            ab.as_raw_mut().copy_from_slice(&interleaved);
            let planar_unit = ab.to_planar();
            assert_eq!(planar_unit[0], left);
            assert_eq!(planar_unit[1], right);

            ab.set_gain(0.5);
            let planar_half = ab.to_planar();
            for i in 0..len {
                assert!((planar_half[0][i] - left[i] * 0.5).abs() < 1e-6);
                assert!((planar_half[1][i] - right[i] * 0.5).abs() < 1e-6);
            }
            pool.return_audio_buffer(ab);
        }
    }
}

#[test]
fn simd_pcm_conversions_match_scalar_across_lengths_and_edge_cases() {
    // Sanity-check canonical constants.
    assert_eq!(F32_FROM_I8 * 128.0, 1.0);
    assert_eq!(F32_TO_I8, 127.0);
    assert_eq!(F32_FROM_I16 * 32_768.0, 1.0);
    assert_eq!(F32_TO_I16, 32_767.0);
    assert_eq!(F32_FROM_I24 * 8_388_608.0, 1.0);
    assert_eq!(F32_TO_I24, 8_388_607.0);
    assert_eq!(F32_FROM_I32 * 2_147_483_648.0, 1.0);
    const {
        assert!(F32_TO_I32_SAFE < 2_147_483_648.0);
    }

    let edge_floats: [f32; 11] = [
        -2.0,
        f32::NEG_INFINITY,
        -1.0,
        -0.5,
        -0.0,
        0.0,
        f32::NAN,
        0.5,
        0.999_999_94,
        1.0,
        2.0,
    ];

    for &len in &PARITY_LENGTHS {
        // Build deterministic test vector mixing edge cases and smooth ramps.
        let floats: Vec<f32> = (0..len)
            .map(|i| {
                if i < edge_floats.len() {
                    edge_floats[i]
                } else {
                    ((i as f32) / (len.max(1) as f32)) * 2.4 - 1.2
                }
            })
            .collect();

        // --- f32 -> i16 -> f32 ---
        let mut got_i16 = vec![0i16; len];
        convert_f32_to_i16(&floats, &mut got_i16);
        let exp_i16: Vec<i16> = floats
            .iter()
            .map(|&s| (scalar_sanitize_unit(s) * F32_TO_I16) as i16)
            .collect();
        assert_eq!(got_i16, exp_i16, "convert_f32_to_i16 mismatch at len={len}");

        let mut i16_in: Vec<i16> = (0..len)
            .map(|i| {
                ((i as i32) * 3571 - 32_768).clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
            })
            .collect();
        if len >= 1 {
            i16_in[0] = i16::MIN;
        }
        if len >= 2 {
            i16_in[len - 1] = i16::MAX;
        }
        let mut got_f32 = vec![0.0f32; len];
        convert_i16_to_f32(&i16_in, &mut got_f32);
        let exp_f32: Vec<f32> = i16_in
            .iter()
            .map(|&v| f32::from(v) * F32_FROM_I16)
            .collect();
        assert_eq!(got_f32, exp_f32, "convert_i16_to_f32 mismatch at len={len}");
        if len >= 1 {
            assert_eq!(got_f32[0], -1.0, "i16::MIN must map to -1.0");
        }

        // --- f32 -> i24 packed -> f32 ---
        let mut got_i24_packed = vec![0u8; len * 3];
        convert_f32_to_i24_packed(&floats, &mut got_i24_packed);
        let mut exp_i24_packed = Vec::with_capacity(len * 3);
        for &s in &floats {
            let v = (scalar_sanitize_unit(s) * F32_TO_I24) as i32;
            exp_i24_packed.extend_from_slice(&v.to_le_bytes()[0..3]);
        }
        assert_eq!(
            got_i24_packed, exp_i24_packed,
            "convert_f32_to_i24_packed mismatch at len={len}"
        );

        let mut got_f32_from_packed = vec![0.0f32; len];
        convert_i24_packed_to_f32(&got_i24_packed, &mut got_f32_from_packed);
        let exp_f32_from_packed: Vec<f32> = got_i24_packed
            .as_chunks::<3>()
            .0
            .iter()
            .map(|c| ((i32::from_le_bytes([0, c[0], c[1], c[2]]) >> 8) as f32) * F32_FROM_I24)
            .collect();
        assert_eq!(
            got_f32_from_packed, exp_f32_from_packed,
            "convert_i24_packed_to_f32 mismatch at len={len}"
        );

        // --- f32 -> i24 in i32 -> f32 ---
        let mut got_i24_i32 = vec![0i32; len];
        convert_f32_to_i24_in_i32(&floats, &mut got_i24_i32);
        let exp_i24_i32: Vec<i32> = floats
            .iter()
            .map(|&s| (scalar_sanitize_unit(s) * F32_TO_I24) as i32)
            .collect();
        assert_eq!(
            got_i24_i32, exp_i24_i32,
            "convert_f32_to_i24_in_i32 mismatch at len={len}"
        );

        // Include masked 24-bit values with arbitrary upper 8 bits (e.g. 0x0080_0000, 0x12FF_FFFF).
        let mut i24_i32_in: Vec<i32> = (0..len)
            .map(|i| match i % 5 {
                0 => 0x0080_0000, // i24::MIN masked
                1 => 0x007F_FFFF, // i24::MAX
                2 => 0x12FF_FFFF, // -1 with upper garbage byte
                3 => 0,
                _ => ((i as i32) * 71_317) & 0x00FF_FFFF,
            })
            .collect();
        if len >= 1 {
            i24_i32_in[0] = 0x0080_0000;
        }
        let mut got_f32_i24 = vec![0.0f32; len];
        convert_i24_in_i32_to_f32(&i24_i32_in, &mut got_f32_i24);
        let exp_f32_i24: Vec<f32> = i24_i32_in
            .iter()
            .map(|&v| (((v << 8) >> 8) as f32) * F32_FROM_I24)
            .collect();
        assert_eq!(
            got_f32_i24, exp_f32_i24,
            "convert_i24_in_i32_to_f32 mismatch at len={len}"
        );
        if len >= 1 {
            assert_eq!(got_f32_i24[0], -1.0, "0x0080_0000 must sign-extend to -1.0");
        }

        // --- f32 -> i32 -> f32 ---
        let mut got_i32 = vec![0i32; len];
        convert_f32_to_i32(&floats, &mut got_i32);
        let exp_i32: Vec<i32> = floats
            .iter()
            .map(|&s| (scalar_sanitize_unit(s) * 2_147_483_648.0_f32) as i32)
            .collect();
        assert_eq!(got_i32, exp_i32, "convert_f32_to_i32 mismatch at len={len}");

        let mut i32_in: Vec<i32> = (0..len)
            .map(|i| {
                (i as i32)
                    .wrapping_mul(123_456_789)
                    .wrapping_sub(1_000_000_000)
            })
            .collect();
        if len >= 1 {
            i32_in[0] = i32::MIN;
        }
        if len >= 2 {
            i32_in[len - 1] = i32::MAX;
        }
        let mut got_f32_i32 = vec![0.0f32; len];
        convert_i32_to_f32(&i32_in, &mut got_f32_i32);
        let exp_f32_i32: Vec<f32> = i32_in.iter().map(|&v| (v as f32) * F32_FROM_I32).collect();
        assert_eq!(
            got_f32_i32, exp_f32_i32,
            "convert_i32_to_f32 mismatch at len={len}"
        );
        if len >= 1 {
            assert_eq!(got_f32_i32[0], -1.0, "i32::MIN must map to -1.0");
        }
    }

    // Explicit saturation check on full-scale +1.0 / -1.0 / +Inf / -Inf / NaN across SIMD & tail lanes.
    let edge_vec = vec![
        -2.0_f32,
        f32::NEG_INFINITY,
        -1.0,
        0.0,
        f32::NAN,
        1.0,
        2.0,
        f32::INFINITY,
        1.0,  // tail lane 0
        -1.0, // tail lane 1
        f32::NAN,
    ];
    let mut i32_out = vec![0i32; edge_vec.len()];
    convert_f32_to_i32(&edge_vec, &mut i32_out);
    assert_eq!(
        i32_out,
        vec![
            i32::MIN,
            i32::MIN,
            i32::MIN,
            0,
            0,
            i32::MAX,
            i32::MAX,
            i32::MAX,
            i32::MAX,
            i32::MIN,
            0,
        ],
        "+1.0_f32 must saturate cleanly to i32::MAX without signed-integer overflow in both SIMD and tail lanes"
    );
}
