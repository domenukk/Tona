//! Deterministic audio-reactive video stage frame renderer and full-resolution GIF exporter
//! for `tona_studio_wasm` (`render_video_stage_frame`, `export_video`, `M25.3`, `M39.9`).
//!
//! Unplayable raw RGB565 `.mp4` synthesis has been removed (`M39.9`); playable muxed audio+video
//! export on Web runs via `src/worker/web_video_muxer.ts` (`MediaRecorder` / `WebCodecs`).

use alloc::{string::String, vec::Vec};

use serde::Serialize;

use crate::{
    bridge_commands::BridgeCommandRequest,
    bridge_events::{ev_f64, ev_str},
    worker::{AudioWorkletTelemetrySnapshot, WasmStudioWorker},
};

const GIF_CENTISECS_PER_SEC: f64 = 100.0;
const MIN_GIF_DELAY_CS: u16 = 1;
const MAX_WASM_GIF_FRAMES: usize = 18_000;
const MAX_AUDIO_STEP_FRAMES: usize = 4_096;
const MIN_AUDIO_STEP_FRAMES: usize = 64;
const GIF_SAMPLE_RATE_HZ: f32 = 24_000.0;
const GIF_TRAILER_BYTE: u8 = 0x3B;

#[derive(Debug, Serialize)]
struct VideoMuxerRequiredDto<'a> {
    status: &'static str,
    code: &'static str,
    format: &'a str,
    width: u32,
    height: u32,
    fps: f32,
    duration_seconds: f64,
    preset: &'a str,
    message: &'static str,
}

fn extract_video_out_params_from_graph(
    graph: &tonalang::types::CompiledGraph,
    source: &str,
    explicit: &[f32],
) -> Vec<f32> {
    const SLOT_KEYS: [(usize, &str); 12] = [
        (0, "bloom"),
        (1, "kaleidoscope"),
        (2, "reactivity"),
        (4, "zoom"),
        (5, "rotation"),
        (8, "color_theme"),
        (9, "hue_shift"),
        (10, "aberration"),
        (11, "vignette"),
        (13, "speed"),
        (14, "contrast"),
        (15, "strobe"),
    ];
    let mut params = alloc::vec![
        0.85_f32, // [0] bloom
        1.00,     // [1] kaleidoscope
        1.15,     // [2] reactivity
        0.10,     // [3] camera_shake
        1.00,     // [4] zoom
        0.00,     // [5] rotation
        0.00,     // [6] spectrum_mode
        0.00,     // [7] scope_mode
        0.00,     // [8] color_theme
        0.00,     // [9] hue_shift
        0.18,     // [10] aberration
        0.40,     // [11] vignette
        0.00,     // [12] mirror_mode
        1.00,     // [13] speed
        1.08,     // [14] contrast
        0.00,     // [15] strobe
        0.25,     // [16] morph
    ];
    for node in graph.nodes.values() {
        if !node.module_type.eq_ignore_ascii_case("VideoOut") {
            continue;
        }
        for (slot, key) in SLOT_KEYS {
            if let Some(val) = node.params.get(key).and_then(serde_json::Value::as_f64)
                && val.is_finite()
            {
                params[slot] = val as f32;
            }
        }
        break;
    }
    // Deterministically modulate hue/kaleidoscope when a custom `shader` block is present in `.tona`.
    if let Some(sh_idx) = source.find("shader") {
        let tail = &source[sh_idx..];
        if tail.starts_with("shader:") || tail.starts_with("shader ") {
            let mut hash = 2_166_136_261_u32;
            for b in tail.bytes().take(256) {
                hash ^= u32::from(b);
                hash = hash.wrapping_mul(16_777_619);
            }
            let phase = ((hash & 0xFFFF) as f32) / 65_535.0;
            params[9] += phase * core::f32::consts::TAU;
            params[1] = (params[1] + 1.0 + ((hash >> 16) % 5) as f32).clamp(1.0, 8.0);
        }
    }
    if !explicit.is_empty() {
        let is_ui_short = explicit.len() <= 2 || explicit.len() == 14;
        if is_ui_short {
            if let Some(&b) = explicit.first() {
                params[0] = (b * 1.4).clamp(0.0, 2.0);
            }
            if let Some(&s) = explicit.get(1) {
                params[15] = s.clamp(0.0, 1.0);
            }
        } else {
            for (i, &v) in explicit.iter().take(params.len()).enumerate() {
                if v.is_finite() {
                    params[i] = v;
                }
            }
        }
    }
    params
}

#[derive(Debug, Clone)]
struct AudioVisualFeatures {
    rms: f32,
    peak: f32,
    beat: f32,
    bands: [f32; 16],
    scope: [f32; 64],
}

fn db_to_linear(db: f32) -> f32 {
    if !db.is_finite() || db <= -119.0 {
        0.0
    } else {
        10.0_f32.powf(db / 20.0).clamp(0.0, 2.0)
    }
}

fn canonicalize_preset_slug(raw: Option<&str>, source: &str) -> String {
    if let Some(name) = raw.map(str::trim).filter(|s| {
        !s.is_empty() && !s.eq_ignore_ascii_case("from_script") && !s.eq_ignore_ascii_case("auto")
    }) {
        return name.trim_start_matches('#').to_ascii_lowercase();
    }
    for line in source.lines() {
        let active = line.split("//").next().unwrap_or("").trim();
        if let Some(vid_pos) = active.find("VideoOut(") {
            let tail = &active[vid_pos + 9..];
            let call_body = tail.split(')').next().unwrap_or(tail);
            if let Some(hash_pos) = call_body.find('#') {
                let slug: String = call_body[hash_pos + 1..]
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if !slug.is_empty() {
                    return slug.to_ascii_lowercase();
                }
            }
        }
    }
    String::from("cyberpunk_spectrum")
}

fn preset_palette(preset: &str) -> ([f32; 3], [f32; 3], [f32; 3]) {
    match preset {
        "acid_oscilloscope" | "oscilloscope" => {
            ([0.02, 0.08, 0.04], [0.15, 0.96, 0.42], [0.82, 1.00, 0.25])
        }
        "kaleidoscope_tunnel" | "kaleidoscope" => {
            ([0.05, 0.02, 0.12], [0.95, 0.22, 0.78], [0.24, 0.85, 1.00])
        }
        "minimal_grid" | "minimal" => ([0.06, 0.07, 0.09], [0.78, 0.84, 0.92], [0.32, 0.68, 0.96]),
        "crt_synthwave" | "synthwave" => {
            ([0.08, 0.02, 0.14], [1.00, 0.34, 0.56], [0.98, 0.78, 0.22])
        }
        "halftone_pulse" | "halftone" => {
            ([0.04, 0.04, 0.06], [0.96, 0.52, 0.18], [0.20, 0.92, 0.84])
        }
        _ => ([0.03, 0.04, 0.11], [0.00, 0.88, 1.00], [0.72, 0.28, 1.00]),
    }
}

fn extract_features_from_pcm(left: &[f32], right: &[f32], beat: f32) -> AudioVisualFeatures {
    let len = left.len().min(right.len());
    if len == 0 {
        return AudioVisualFeatures {
            rms: 0.08,
            peak: 0.15,
            beat,
            bands: [0.12; 16],
            scope: [0.0; 64],
        };
    }
    let mut sum_sq = 0.0_f32;
    let mut peak = 0.0_f32;
    for i in 0..len {
        let m = f32::midpoint(left[i], right[i]);
        sum_sq += m * m;
        let p = left[i].abs().max(right[i].abs());
        if p > peak {
            peak = p;
        }
    }
    let rms = (sum_sq / (len as f32)).sqrt().clamp(0.0, 1.5);
    let mut scope = [0.0_f32; 64];
    for (idx, slot) in scope.iter_mut().enumerate() {
        let src_i = (idx * len) / 64;
        *slot = f32::midpoint(left[src_i], right[src_i]).clamp(-1.0, 1.0);
    }
    let mut bands = [0.0_f32; 16];
    let chunk = (len / 16).max(1);
    for (b_idx, band) in bands.iter_mut().enumerate() {
        let start = (b_idx * chunk).min(len.saturating_sub(1));
        let end = (start + chunk).min(len);
        let mut diff_energy = 0.0_f32;
        let mut prev = left[start];
        for &s in &left[start..end] {
            diff_energy += (s - prev).abs() + s.abs() * 0.35;
            prev = s;
        }
        *band = (diff_energy / ((end - start).max(1) as f32) * 1.8).clamp(0.0, 1.0);
    }
    AudioVisualFeatures {
        rms,
        peak: peak.clamp(0.0, 1.5),
        beat,
        bands,
        scope,
    }
}

fn extract_features_from_telemetry(
    snap: &AudioWorkletTelemetrySnapshot,
    beat: f32,
) -> AudioVisualFeatures {
    let peak = snap
        .peak_l
        .unwrap_or_else(|| db_to_linear(snap.peak_db))
        .max(snap.peak_r.unwrap_or(0.0))
        .clamp(0.0, 1.5);
    let rms = snap
        .rms_l
        .unwrap_or_else(|| db_to_linear(snap.rms_db))
        .max(snap.rms_r.unwrap_or(0.0))
        .clamp(0.0, 1.5);
    let mut bands = [0.10_f32; 16];
    if snap.spectrum_bins.is_empty() {
        for (i, slot) in bands.iter_mut().enumerate() {
            let phase = beat * 1.5 + (i as f32) * 0.45;
            *slot = (rms * 0.75 + 0.18 * phase.sin().abs()).clamp(0.04, 1.0);
        }
    } else {
        let n = snap.spectrum_bins.len();
        for (i, slot) in bands.iter_mut().enumerate() {
            let src_val = snap.spectrum_bins[(i * n) / 16];
            let norm = if src_val < 0.0 {
                ((src_val + 85.0) / 85.0).clamp(0.02, 1.0)
            } else {
                src_val.clamp(0.02, 1.0)
            };
            *slot = norm;
        }
    }
    let mut scope = [0.0_f32; 64];
    let src_scope = if snap.scope_samples.is_empty() {
        &snap.scope_samples_l
    } else {
        &snap.scope_samples
    };
    if !src_scope.is_empty() {
        let n = src_scope.len();
        for (i, slot) in scope.iter_mut().enumerate() {
            *slot = src_scope[(i * n) / 64].clamp(-1.0, 1.0);
        }
    }
    AudioVisualFeatures {
        rms,
        peak,
        beat,
        bands,
        scope,
    }
}

fn render_audio_reactive_rgba_frame_into(
    rgba: &mut Vec<u8>,
    width: u32,
    height: u32,
    preset: &str,
    shader_params: &[f32],
    features: &AudioVisualFeatures,
    frame_index: u64,
) {
    let w = width as usize;
    let h = height as usize;
    rgba.resize(w * h * 4, 255);
    let (bg, pri, sec) = preset_palette(preset);

    let is_ui_short = shader_params.len() <= 2 || shader_params.len() == 14;
    let bloom = if is_ui_short {
        shader_params.first().copied().unwrap_or(0.55) * 1.4
    } else {
        shader_params.first().copied().unwrap_or(0.85)
    }
    .clamp(0.0, 2.0);
    let strobe = if is_ui_short {
        shader_params.get(1).copied().unwrap_or(0.0)
    } else {
        shader_params.get(15).copied().unwrap_or(0.0)
    }
    .clamp(0.0, 1.0);
    let reactivity = if is_ui_short {
        1.15
    } else {
        shader_params
            .get(2)
            .copied()
            .unwrap_or(1.15)
            .clamp(0.1, 3.0)
    };
    let hue_shift = if is_ui_short {
        0.0
    } else {
        shader_params.get(9).copied().unwrap_or(0.0)
    };

    let kaleidoscope = if is_ui_short {
        1.0
    } else {
        shader_params.get(1).copied().unwrap_or(1.0).clamp(1.0, 8.0)
    };
    let zoom = if is_ui_short {
        1.0
    } else {
        shader_params
            .get(4)
            .copied()
            .unwrap_or(1.0)
            .clamp(0.25, 4.0)
    };
    let speed = if is_ui_short {
        1.0
    } else {
        shader_params
            .get(13)
            .copied()
            .unwrap_or(1.0)
            .clamp(0.1, 4.0)
    };

    let beat_pulse = (1.0 - features.beat.fract()) * (0.25 + features.peak * reactivity);
    let strobe_flash = if strobe > 0.05 && frame_index.is_multiple_of(2) {
        strobe * 0.35
    } else {
        0.0
    };
    let hue_cos = hue_shift.cos();
    let hue_sin = hue_shift.sin();
    let apply_hue = |rgb: [f32; 3]| -> [f32; 3] {
        if hue_shift.abs() < 1.0e-4 {
            return rgb;
        }
        let luma = 0.299 * rgb[0] + 0.587 * rgb[1] + 0.114 * rgb[2];
        let u = rgb[0] - luma;
        let v = rgb[2] - luma;
        let ru = u * hue_cos - v * hue_sin;
        let rv = u * hue_sin + v * hue_cos;
        [
            (luma + ru).clamp(0.0, 1.0),
            (luma - 0.509 * ru - 0.194 * rv).clamp(0.0, 1.0),
            (luma + rv).clamp(0.0, 1.0),
        ]
    };
    let pri = apply_hue(pri);
    let sec = apply_hue(sec);

    let inv_w = 1.0 / (w.max(1) as f32);
    let inv_h = 1.0 / (h.max(1) as f32);
    let bar_intensity = 0.65 + 0.35 * bloom.min(1.2);
    let scope_scale = (0.7 + 0.3 * bloom) / 0.025;
    let wave_amp = 0.18 + 0.35 * features.rms;
    let beat_phase = features.beat * 1.2 * speed + hue_shift;
    let frame_phase = (frame_index as f32) * 0.07 * speed;
    let use_kaleido = kaleidoscope > 1.05;
    let mut cols: Vec<(f32, f32, f32, f32)> = Vec::with_capacity(w);
    for x in 0..w {
        let nx = (x as f32) * inv_w;
        let cx = ((nx - 0.5) * 2.0) / zoom;
        let col_vig = 1.0 - 0.28 * cx * cx;
        let band_idx = ((nx * 16.0) as usize).min(15);
        let bar_top = 1.0 - (features.bands[band_idx] * reactivity).clamp(0.0, 1.0) * 0.82;
        let scope_idx = ((nx * 64.0) as usize).min(63);
        let scope_y = 0.5 - features.scope[scope_idx] * 0.36;
        let fold_x = if use_kaleido {
            (cx * kaleidoscope).sin()
        } else {
            cx
        };
        let wave_x = (fold_x * 4.0 + beat_phase).sin();
        cols.push((col_vig, bar_top, scope_y, wave_x));
    }

    for y in 0..h {
        let ny = (y as f32) * inv_h;
        let cy = ((ny - 0.5) * 2.0) / zoom;
        let row_vignette = (1.0 - 0.32 * cy * cy).clamp(0.3, 1.0);
        let row_wave = (cy * 3.0 + frame_phase).cos().abs() * wave_amp;
        let row_base = y * w * 4;
        for (x, &(col_vig, bar_top, scope_y, wave_x)) in cols.iter().enumerate() {
            let vignette = (row_vignette * col_vig).clamp(0.25, 1.0);
            let bar_fill = if ny >= bar_top { bar_intensity } else { 0.0 };
            let scope_dist = (ny - scope_y).abs();
            let scope_glow = if scope_dist < 0.025 {
                (0.025 - scope_dist) * scope_scale
            } else {
                0.0
            };
            let wave = wave_x.abs() * row_wave;

            let r_f = (bg[0]
                + pri[0] * (bar_fill * 0.72 + wave)
                + sec[0] * (scope_glow + beat_pulse * 0.30)
                + strobe_flash)
                * vignette;
            let g_f = (bg[1]
                + pri[1] * (bar_fill * 0.72 + scope_glow * 0.55)
                + sec[1] * (wave + beat_pulse * 0.25)
                + strobe_flash)
                * vignette;
            let b_f = (bg[2]
                + pri[2] * (scope_glow * 0.65 + wave)
                + sec[2] * (bar_fill * 0.78 + beat_pulse * 0.35)
                + strobe_flash)
                * vignette;

            let px = row_base + x * 4;
            rgba[px] = (r_f.clamp(0.0, 1.0) * 255.0) as u8;
            rgba[px + 1] = (g_f.clamp(0.0, 1.0) * 255.0) as u8;
            rgba[px + 2] = (b_f.clamp(0.0, 1.0) * 255.0) as u8;
            rgba[px + 3] = 255;
        }
    }
}

fn render_audio_reactive_rgba_frame(
    width: u32,
    height: u32,
    preset: &str,
    shader_params: &[f32],
    features: &AudioVisualFeatures,
    frame_index: u64,
) -> Vec<u8> {
    let mut rgba = Vec::with_capacity((width as usize) * (height as usize) * 4);
    render_audio_reactive_rgba_frame_into(
        &mut rgba,
        width,
        height,
        preset,
        shader_params,
        features,
        frame_index,
    );
    rgba
}

fn encode_rgba_as_bmp32(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let pixel_bytes = (width as usize) * (height as usize) * 4;
    let file_size = 54 + pixel_bytes;
    let mut bmp = Vec::with_capacity(file_size);
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&(file_size as u32).to_le_bytes());
    bmp.extend_from_slice(&0_u32.to_le_bytes());
    bmp.extend_from_slice(&54_u32.to_le_bytes());
    bmp.extend_from_slice(&40_u32.to_le_bytes());
    bmp.extend_from_slice(&(width as i32).to_le_bytes());
    bmp.extend_from_slice(&(-(height as i32)).to_le_bytes());
    bmp.extend_from_slice(&1_u16.to_le_bytes());
    bmp.extend_from_slice(&32_u16.to_le_bytes());
    bmp.extend_from_slice(&0_u32.to_le_bytes());
    bmp.extend_from_slice(&(pixel_bytes as u32).to_le_bytes());
    bmp.extend_from_slice(&2835_i32.to_le_bytes());
    bmp.extend_from_slice(&2835_i32.to_le_bytes());
    bmp.extend_from_slice(&0_u32.to_le_bytes());
    bmp.extend_from_slice(&0_u32.to_le_bytes());
    for px in rgba.as_chunks::<4>().0 {
        bmp.push(px[2]);
        bmp.push(px[1]);
        bmp.push(px[0]);
        bmp.push(px[3]);
    }
    bmp
}

fn write_gif89a_header(out: &mut Vec<u8>, width: u16, height: u16) {
    out.extend_from_slice(b"GIF89a");
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.push(0xF7);
    out.push(0x00);
    out.push(0x00);
    for idx in 0_u16..256 {
        let r3 = (idx >> 5) & 0x07;
        let g3 = (idx >> 2) & 0x07;
        let b2 = idx & 0x03;
        out.push(((r3 * 255) / 7) as u8);
        out.push(((g3 * 255) / 7) as u8);
        out.push(((b2 * 255) / 3) as u8);
    }
    out.extend_from_slice(&[
        0x21, 0xFF, 0x0B, b'N', b'E', b'T', b'S', b'C', b'A', b'P', b'E', b'2', b'.', b'0', 0x03,
        0x01, 0x00, 0x00, 0x00,
    ]);
}

fn append_gif89a_frame(out: &mut Vec<u8>, width: u16, height: u16, delay_cs: u16, rgba: &[u8]) {
    out.extend_from_slice(&[0x21, 0xF9, 0x04, 0x00]);
    out.extend_from_slice(&delay_cs.max(MIN_GIF_DELAY_CS).to_le_bytes());
    out.extend_from_slice(&[0x00, 0x00]);
    out.push(0x2C);
    out.extend_from_slice(&0_u16.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.push(0x00);
    out.push(0x08);

    let mut bit_buf: u32 = 0;
    let mut bit_len: u32 = 0;
    let mut sub_bytes: Vec<u8> = Vec::with_capacity(255);
    let push_code9 = |code: u16,
                      bit_buf: &mut u32,
                      bit_len: &mut u32,
                      sub_bytes: &mut Vec<u8>,
                      out: &mut Vec<u8>| {
        *bit_buf |= u32::from(code & 0x1FF) << *bit_len;
        *bit_len += 9;
        while *bit_len >= 8 {
            sub_bytes.push((*bit_buf & 0xFF) as u8);
            *bit_buf >>= 8;
            *bit_len -= 8;
            if sub_bytes.len() == 255 {
                out.push(255);
                out.extend_from_slice(sub_bytes);
                sub_bytes.clear();
            }
        }
    };
    for (i, px) in rgba.as_chunks::<4>().0.iter().enumerate() {
        if i % 126 == 0 {
            push_code9(256, &mut bit_buf, &mut bit_len, &mut sub_bytes, out);
        }
        let r3 = (px[0] >> 5) & 0x07;
        let g3 = (px[1] >> 5) & 0x07;
        let b2 = (px[2] >> 6) & 0x03;
        let pal_idx = (r3 << 5) | (g3 << 2) | b2;
        push_code9(
            u16::from(pal_idx),
            &mut bit_buf,
            &mut bit_len,
            &mut sub_bytes,
            out,
        );
    }
    push_code9(257, &mut bit_buf, &mut bit_len, &mut sub_bytes, out);
    if bit_len > 0 {
        sub_bytes.push((bit_buf & 0xFF) as u8);
    }
    if !sub_bytes.is_empty() {
        out.push(sub_bytes.len() as u8);
        out.extend_from_slice(&sub_bytes);
    }
    out.push(0x00);
}

impl WasmStudioWorker {
    /// Renders a single deterministic audio-reactive video stage frame (`render_video_stage_frame`).
    pub(crate) fn execute_render_video_stage_frame(
        &mut self,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        let ev = req.event.as_ref();
        let req_width = req
            .width
            .or_else(|| ev.and_then(|e| ev_f64(e, "width").map(|v| v as u32)));
        let req_height = req
            .height
            .or_else(|| ev.and_then(|e| ev_f64(e, "height").map(|v| v as u32)));
        let width = (req_width.unwrap_or(320).clamp(16, 1920) & !1).max(2);
        let height = (req_height.unwrap_or(180).clamp(16, 1080) & !1).max(2);

        let code = req
            .code
            .as_deref()
            .or(req.source.as_deref())
            .unwrap_or(&self.core.state.code_text);
        let raw_preset = req
            .preset
            .as_deref()
            .or_else(|| ev.and_then(|e| ev_str(e, "preset")));
        let preset = canonicalize_preset_slug(raw_preset, code);

        let shader_params: Vec<f32> = if let Some(ref params) = req.shader_params {
            params.clone()
        } else if let Some(arr) = ev
            .and_then(|e| e.get("shader_params"))
            .and_then(serde_json::Value::as_array)
        {
            arr.iter()
                .filter_map(|v| v.as_f64().map(|f| f as f32))
                .collect()
        } else {
            Vec::new()
        };

        let beat = self.core.state().transport.playhead.0 as f32;
        let features = if let Some(ref snap) = self.last_audio_telemetry {
            extract_features_from_telemetry(snap, beat)
        } else {
            let compiled = self.compile_with_host_resolution(code);
            if let Some(graph) = compiled.graph {
                let mut rt = tonalang::runtime::AudioRuntime::new(48_000.0);
                rt.sample_bank
                    .extend(self.sample_bank.iter().map(|(k, v)| (k.clone(), v.clone())));
                rt.load_graph(graph, false);
                rt.current_beat = f64::from(beat.max(0.0));
                rt.play();
                let (left, right) = rt.process_block(256);
                extract_features_from_pcm(&left, &right, beat)
            } else {
                extract_features_from_pcm(&[], &[], beat)
            }
        };

        self.video_frame_counter = self.video_frame_counter.saturating_add(1);
        let frame_index = self.video_frame_counter;
        let rgba_bytes = render_audio_reactive_rgba_frame(
            width,
            height,
            &preset,
            &shader_params,
            &features,
            frame_index,
        );
        let bmp_bytes = encode_rgba_as_bmp32(width, height, &rgba_bytes);

        (
            crate::wasm_dtos::to_json_val(&crate::wasm_dtos::VideoStageFrameDto {
                status: "video_stage_frame_rendered",
                width,
                height,
                rgba_bytes,
                bmp_bytes,
                frame_index,
                preset: &preset,
            }),
            false,
        )
    }

    /// Exports an audio-reactive full-resolution GIF rendered from the compiled DSP graph
    /// (`export_video`, `M39.9`). Rejects unplayable raw RGB565 `.mp4` synthesis honestly and
    /// directs Web callers to `web_video_muxer.ts` (`MediaRecorder` / `WebCodecs`).
    pub(crate) fn execute_export_video(
        &self,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        let ev = req.event.as_ref();
        let format_raw = req
            .format
            .as_deref()
            .or_else(|| ev.and_then(|e| ev_str(e, "format")))
            .unwrap_or("gif");
        let trimmed_fmt = format_raw.trim();
        let ext = if trimmed_fmt.eq_ignore_ascii_case("gif") {
            "gif"
        } else if trimmed_fmt.eq_ignore_ascii_case("webm") {
            "webm"
        } else {
            "mp4"
        };
        let req_width = req
            .width
            .or_else(|| ev.and_then(|e| ev_f64(e, "width").map(|v| v as u32)));
        let req_height = req
            .height
            .or_else(|| ev.and_then(|e| ev_f64(e, "height").map(|v| v as u32)));
        let width = (req_width.unwrap_or(320).clamp(16, 1920) & !1).max(2);
        let height = (req_height.unwrap_or(180).clamp(16, 1080) & !1).max(2);
        let fps = req
            .fps
            .or_else(|| ev.and_then(|e| ev_f64(e, "fps").map(|v| v as f32)))
            .unwrap_or(30.0)
            .clamp(1.0, 120.0);

        let code = self.resolve_export_source_with_workspace_files(
            req.code.as_deref().or(req.source.as_deref()),
            ev,
        );
        let raw_preset = req
            .preset
            .as_deref()
            .or_else(|| ev.and_then(|e| ev_str(e, "preset")));
        let preset = canonicalize_preset_slug(raw_preset, &code);

        let explicit_dur = req
            .video_duration_seconds
            .or_else(|| req.duration_seconds.map(f64::from))
            .or_else(|| ev.and_then(|e| ev_f64(e, "duration_seconds")))
            .filter(|d| d.is_finite() && *d > 0.0);

        let compiled = self.compile_with_host_resolution(&code);
        let Some(graph) = compiled.graph else {
            if ext != "gif" {
                return (
                    crate::wasm_dtos::to_json_val(&VideoMuxerRequiredDto {
                        status: "error",
                        code: "web_video_muxer_required",
                        format: ext,
                        width,
                        height,
                        fps,
                        duration_seconds: explicit_dur.unwrap_or(8.0),
                        preset: &preset,
                        message: "Unplayable raw RGB565 MP4 synthesis has been removed; use browser web_video_muxer (WebCodecs/MediaRecorder) for real muxed audio+video export or choose GIF.",
                    }),
                    false,
                );
            }
            return (
                crate::wasm_dtos::error_response_val(
                    "Failed to compile audio graph for video export",
                ),
                false,
            );
        };

        let req_start_beat = req
            .start_beat
            .or_else(|| ev.and_then(|e| ev_f64(e, "start_beat")));
        let req_end_beat = req
            .end_beat
            .or_else(|| ev.and_then(|e| ev_f64(e, "end_beat")));
        let req_section = req
            .section_name
            .as_deref()
            .or_else(|| ev.and_then(|e| ev_str(e, "section_name")));
        let (start_beat, duration_seconds) =
            tonalang::workspace::export_and_bundle::resolve_scoped_video_export_window(
                &code,
                &graph,
                explicit_dur,
                req_start_beat,
                req_end_beat,
                req_section,
            );

        if ext != "gif" {
            return (
                crate::wasm_dtos::to_json_val(&VideoMuxerRequiredDto {
                    status: "error",
                    code: "web_video_muxer_required",
                    format: ext,
                    width,
                    height,
                    fps,
                    duration_seconds,
                    preset: &preset,
                    message: "Unplayable raw RGB565 MP4 synthesis has been removed; use browser web_video_muxer (WebCodecs/MediaRecorder) for real muxed audio+video export or choose GIF.",
                }),
                false,
            );
        }

        let explicit_params = req.shader_params.as_deref().unwrap_or(&[]);
        let shader_params = extract_video_out_params_from_graph(&graph, &code, explicit_params);

        let requested_frames = ((duration_seconds * f64::from(fps)).round() as usize).max(1);
        let target_frame_count = requested_frames.min(MAX_WASM_GIF_FRAMES);
        let frame_delays_cs =
            tonalang::workspace::export_and_bundle::compute_bresenham_gif_delays_cs(
                duration_seconds,
                target_frame_count,
            );

        let effective_bpm = if graph.bpm.is_finite() && graph.bpm > 0.0 {
            graph.bpm.max(20.0)
        } else {
            120.0
        };
        let tempo_map = tonalang::ffi_offline_render::build_tempo_map_with_fallback_bpm(
            Some(&graph),
            effective_bpm,
        );
        let end_beat = tempo_map.beat_after_duration_secs(start_beat, duration_seconds);
        let render_beats = (end_beat - start_beat)
            .max(duration_seconds * (effective_bpm / 60.0))
            .max(1.0);
        let mut rt = tonalang::runtime::AudioRuntime::new(GIF_SAMPLE_RATE_HZ);
        rt.sample_bank
            .extend(self.sample_bank.iter().map(|(k, v)| (k.clone(), v.clone())));
        rt.load_graph(graph, false);
        tonalang::ffi_offline_render::prepare_offline_runtime_window(
            &mut rt,
            start_beat,
            render_beats,
        );
        rt.play();

        let gif_w = u16::try_from(width).unwrap_or(1920);
        let gif_h = u16::try_from(height).unwrap_or(1080);
        let mut video_bytes = Vec::with_capacity(1024 + target_frame_count * 512);
        write_gif89a_header(&mut video_bytes, gif_w, gif_h);

        let mut emitted_cs = 0_u64;
        let mut rendered_audio_samples = 0_usize;
        let mut rgba = Vec::with_capacity((gif_w as usize) * (gif_h as usize) * 4);
        for (frame_idx, delay_cs) in frame_delays_cs.into_iter().enumerate() {
            emitted_cs = emitted_cs.saturating_add(u64::from(delay_cs));
            let next_time_sec = (emitted_cs as f64) / GIF_CENTISECS_PER_SEC;
            let target_samples = (next_time_sec * f64::from(GIF_SAMPLE_RATE_HZ)).round() as usize;
            let total_step = target_samples
                .saturating_sub(rendered_audio_samples)
                .max(MIN_AUDIO_STEP_FRAMES);
            let mut rem = total_step;
            let mut last_left = Vec::new();
            let mut last_right = Vec::new();
            while rem > 0 {
                let chunk = rem.min(MAX_AUDIO_STEP_FRAMES);
                let (l, r) = rt.process_block(chunk);
                last_left = l;
                last_right = r;
                rem -= chunk;
            }
            rendered_audio_samples = rendered_audio_samples.saturating_add(total_step);
            let beat = rt.current_beat as f32;
            let features = extract_features_from_pcm(&last_left, &last_right, beat);
            render_audio_reactive_rgba_frame_into(
                &mut rgba,
                u32::from(gif_w),
                u32::from(gif_h),
                &preset,
                &shader_params,
                &features,
                (frame_idx + 1) as u64,
            );
            append_gif89a_frame(&mut video_bytes, gif_w, gif_h, delay_cs, &rgba);
        }
        video_bytes.push(GIF_TRAILER_BYTE);

        let actual_duration_seconds = (emitted_cs as f64) / GIF_CENTISECS_PER_SEC;

        let mut slots = crate::export_slots::BinaryExportSlotsDto::default();
        let video_bytes =
            crate::export_slots::stash_bytes_or_inline(&mut slots, "video_bytes", video_bytes);
        (
            crate::wasm_dtos::to_json_val(&crate::wasm_dtos::VideoExportedDto {
                status: "video_exported",
                video_bytes,
                format: ext,
                width: u32::from(gif_w),
                height: u32::from(gif_h),
                fps,
                frame_count: target_frame_count,
                duration_seconds: actual_duration_seconds,
                binary_export_slots: slots.into_option(),
            }),
            false,
        )
    }
}
