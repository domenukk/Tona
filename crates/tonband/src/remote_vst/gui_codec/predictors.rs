//! Spatial & Temporal Tile Predictors: AV1-SCC Palette, QOI + Temporal Residual, and LOCO-I / JPEG-LS MED.

use alloc::vec::Vec;

/// Maximum palette entries for flat UI panel/text tiles (`TileCodingMode::Palette`).
pub const MAX_PALETTE_COLORS: usize = 16;

/// QOI-style 64-slot running color hash index: `(r * 3 + g * 5 + b * 7 + a * 11) & 63`.
#[inline]
#[must_use]
pub const fn qoi_color_hash(px: [u8; 4]) -> usize {
    ((px[0] as usize)
        .wrapping_mul(3)
        .wrapping_add((px[1] as usize).wrapping_mul(5))
        .wrapping_add((px[2] as usize).wrapping_mul(7))
        .wrapping_add((px[3] as usize).wrapping_mul(11)))
        & 63
}

/// LOCO-I / JPEG-LS Median Edge Detector (`MED`) spatial predictor from `(N, W, NW)` neighbors.
///
/// Predicts horizontal and vertical UI borders to `0` residual:
/// - `min(N, W)` when `NW >= max(N, W)`
/// - `max(N, W)` when `NW <= min(N, W)`
/// - `N + W - NW` otherwise
#[inline]
#[must_use]
pub fn med_predict(n: u8, w: u8, nw: u8) -> u8 {
    let max_nw = n.max(w);
    let min_nw = n.min(w);
    if nw >= max_nw {
        min_nw
    } else if nw <= min_nw {
        max_nw
    } else {
        (i16::from(n) + i16::from(w) - i16::from(nw)).clamp(0, 255) as u8
    }
}

/// Attempts to encode `tile_rgba` using AV1-SCC style palette + run-length indexing.
/// Returns `Some((palette_len, encoded_bytes))` if the tile contains `1..=16` unique RGBA8 colors.
#[must_use]
pub fn try_encode_palette_tile(tile_rgba: &[u8]) -> Option<(u8, Vec<u8>)> {
    let num_pixels = tile_rgba.len() / 4;
    if num_pixels == 0 {
        return None;
    }

    let mut palette = [[0u8; 4]; MAX_PALETTE_COLORS];
    let mut palette_len = 0usize;

    for i in 0..num_pixels {
        let px = [
            tile_rgba[i * 4],
            tile_rgba[i * 4 + 1],
            tile_rgba[i * 4 + 2],
            tile_rgba[i * 4 + 3],
        ];
        if !palette[..palette_len].contains(&px) {
            if palette_len >= MAX_PALETTE_COLORS {
                return None;
            }
            palette[palette_len] = px;
            palette_len += 1;
        }
    }

    let mut out = Vec::with_capacity(palette_len * 4 + num_pixels / 2);
    for color in &palette[..palette_len] {
        out.extend_from_slice(color);
    }

    let mut i = 0;
    while i < num_pixels {
        let px = [
            tile_rgba[i * 4],
            tile_rgba[i * 4 + 1],
            tile_rgba[i * 4 + 2],
            tile_rgba[i * 4 + 3],
        ];
        let color_idx = match palette[..palette_len].iter().position(|&c| c == px) {
            Some(pos) => pos as u8,
            None => 0,
        };
        let mut run = 1usize;
        while i + run < num_pixels && run < 4096 {
            let next_px = [
                tile_rgba[(i + run) * 4],
                tile_rgba[(i + run) * 4 + 1],
                tile_rgba[(i + run) * 4 + 2],
                tile_rgba[(i + run) * 4 + 3],
            ];
            if next_px != px {
                break;
            }
            run += 1;
        }
        if run <= 15 {
            out.push((((run - 1) as u8) << 4) | (color_idx & 0x0F));
        } else {
            out.push(0xF0 | (color_idx & 0x0F));
            out.extend_from_slice(&(run as u16).to_le_bytes());
        }
        i += run;
    }

    Some((palette_len as u8, out))
}

/// Decodes a `TileCodingMode::Palette` payload back into `num_pixels * 4` RGBA8 bytes.
#[must_use]
pub fn decode_palette_tile(palette_len: u8, payload: &[u8], num_pixels: usize) -> Vec<u8> {
    let pal_count = (palette_len as usize).clamp(1, MAX_PALETTE_COLORS);
    let header_bytes = pal_count * 4;
    let mut out = Vec::with_capacity(num_pixels * 4);
    if payload.len() < header_bytes {
        out.resize(num_pixels * 4, 0);
        return out;
    }

    let mut palette = [[0u8; 4]; MAX_PALETTE_COLORS];
    for (idx, slot) in palette.iter_mut().enumerate().take(pal_count) {
        let base = idx * 4;
        *slot = [
            payload[base],
            payload[base + 1],
            payload[base + 2],
            payload[base + 3],
        ];
    }

    let body = &payload[header_bytes..];
    let mut cursor = 0usize;
    while cursor < body.len() && out.len() < num_pixels * 4 {
        let byte = body[cursor];
        cursor += 1;
        let high_nibble = byte >> 4;
        let color_idx = ((byte & 0x0F) as usize).min(pal_count - 1);
        let run = if high_nibble == 0x0F {
            if cursor + 2 > body.len() {
                break;
            }
            let r = u16::from_le_bytes([body[cursor], body[cursor + 1]]) as usize;
            cursor += 2;
            r
        } else {
            (high_nibble as usize) + 1
        };
        let color = palette[color_idx];
        for _ in 0..run {
            if out.len() >= num_pixels * 4 {
                break;
            }
            out.extend_from_slice(&color);
        }
    }
    out.resize(num_pixels * 4, 0);
    out
}

/// Encodes `curr_rgba` against `ref_rgba` (either temporal reference or motion-compensated patch)
/// using zero-residual run lengths, a 64-slot QOI running color cache, and luma-chroma diffs.
#[must_use]
pub fn encode_temporal_delta(curr_rgba: &[u8], ref_rgba: &[u8]) -> Vec<u8> {
    let num_pixels = (curr_rgba.len() / 4).min(ref_rgba.len() / 4);
    let mut out = Vec::with_capacity(num_pixels);
    let mut running_cache = [[0u8; 4]; 64];

    let mut i = 0;
    while i < num_pixels {
        let b = i * 4;
        let curr_px = [
            curr_rgba[b],
            curr_rgba[b + 1],
            curr_rgba[b + 2],
            curr_rgba[b + 3],
        ];
        let ref_px = [
            ref_rgba[b],
            ref_rgba[b + 1],
            ref_rgba[b + 2],
            ref_rgba[b + 3],
        ];

        if curr_px == ref_px {
            let mut run = 1usize;
            while i + run < num_pixels && run < 4096 {
                let nb = (i + run) * 4;
                if curr_rgba[nb..nb + 4] != ref_rgba[nb..nb + 4] {
                    break;
                }
                run += 1;
            }
            if run <= 62 {
                out.push(0xC0 | ((run - 1) as u8));
            } else {
                out.push(0xFE);
                out.extend_from_slice(&(run as u16).to_le_bytes());
            }
            i += run;
            continue;
        }

        let hash_idx = qoi_color_hash(curr_px);
        if running_cache[hash_idx] == curr_px {
            out.push(hash_idx as u8);
            i += 1;
            continue;
        }
        running_cache[hash_idx] = curr_px;

        encode_residual_pixel(&mut out, curr_px, ref_px);
        i += 1;
    }

    out
}

/// Decodes a `TemporalDelta` or `MotionCompensated` payload against `ref_rgba`.
#[must_use]
pub fn decode_temporal_delta(payload: &[u8], ref_rgba: &[u8], num_pixels: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(num_pixels * 4);
    let mut running_cache = [[0u8; 4]; 64];
    let mut cursor = 0usize;
    let mut px_idx = 0usize;

    while px_idx < num_pixels && cursor < payload.len() {
        let tag = payload[cursor];
        cursor += 1;

        if (0xC0..=0xFD).contains(&tag) {
            let run = ((tag - 0xC0) as usize) + 1;
            for _ in 0..run {
                if px_idx >= num_pixels {
                    break;
                }
                let b = px_idx * 4;
                out.extend_from_slice(&ref_rgba[b..b + 4]);
                px_idx += 1;
            }
        } else if tag == 0xFE {
            if cursor + 2 > payload.len() {
                break;
            }
            let run = u16::from_le_bytes([payload[cursor], payload[cursor + 1]]) as usize;
            cursor += 2;
            for _ in 0..run {
                if px_idx >= num_pixels {
                    break;
                }
                let b = px_idx * 4;
                out.extend_from_slice(&ref_rgba[b..b + 4]);
                px_idx += 1;
            }
        } else if tag <= 0x3F {
            let px = running_cache[tag as usize];
            out.extend_from_slice(&px);
            px_idx += 1;
        } else {
            let b = px_idx * 4;
            let ref_px = [
                ref_rgba[b],
                ref_rgba[b + 1],
                ref_rgba[b + 2],
                ref_rgba[b + 3],
            ];
            let px = decode_residual_pixel(tag, payload, &mut cursor, ref_px);
            running_cache[qoi_color_hash(px)] = px;
            out.extend_from_slice(&px);
            px_idx += 1;
        }
    }

    while px_idx < num_pixels {
        let b = px_idx * 4;
        if b + 4 <= ref_rgba.len() {
            out.extend_from_slice(&ref_rgba[b..b + 4]);
        } else {
            out.extend_from_slice(&[0, 0, 0, 255]);
        }
        px_idx += 1;
    }
    out
}

/// Encodes an intra keyframe tile using the LOCO-I / JPEG-LS Median Edge Detector (`med_predict`).
#[must_use]
pub fn encode_intra_med_tile(tile_rgba: &[u8], width: usize, height: usize) -> Vec<u8> {
    let num_pixels = width * height;
    let mut out = Vec::with_capacity(num_pixels);
    let mut running_cache = [[0u8; 4]; 64];

    let mut i = 0;
    while i < num_pixels {
        let pred_px = spatial_med_pred_at(tile_rgba, width, i);
        let b = i * 4;
        let curr_px = [
            tile_rgba[b],
            tile_rgba[b + 1],
            tile_rgba[b + 2],
            tile_rgba[b + 3],
        ];

        if curr_px == pred_px {
            let mut run = 1usize;
            while i + run < num_pixels && run < 4096 {
                let nb = (i + run) * 4;
                let np = [
                    tile_rgba[nb],
                    tile_rgba[nb + 1],
                    tile_rgba[nb + 2],
                    tile_rgba[nb + 3],
                ];
                if np != spatial_med_pred_at(tile_rgba, width, i + run) {
                    break;
                }
                run += 1;
            }
            if run <= 62 {
                out.push(0xC0 | ((run - 1) as u8));
            } else {
                out.push(0xFE);
                out.extend_from_slice(&(run as u16).to_le_bytes());
            }
            i += run;
            continue;
        }

        let hash_idx = qoi_color_hash(curr_px);
        if running_cache[hash_idx] == curr_px {
            out.push(hash_idx as u8);
            i += 1;
            continue;
        }
        running_cache[hash_idx] = curr_px;

        encode_residual_pixel(&mut out, curr_px, pred_px);
        i += 1;
    }

    out
}

/// Decodes a `TileCodingMode::IntraKeyframe` payload using the LOCO-I / JPEG-LS `med_predict` predictor.
#[must_use]
pub fn decode_intra_med_tile(payload: &[u8], width: usize, height: usize) -> Vec<u8> {
    let num_pixels = width * height;
    let mut out = Vec::with_capacity(num_pixels * 4);
    let mut running_cache = [[0u8; 4]; 64];
    let mut cursor = 0usize;
    let mut px_idx = 0usize;

    while px_idx < num_pixels && cursor < payload.len() {
        let tag = payload[cursor];
        cursor += 1;

        if (0xC0..=0xFD).contains(&tag) {
            let run = ((tag - 0xC0) as usize) + 1;
            for _ in 0..run {
                if px_idx >= num_pixels {
                    break;
                }
                let pred = spatial_med_pred_at(&out, width, px_idx);
                out.extend_from_slice(&pred);
                px_idx += 1;
            }
        } else if tag == 0xFE {
            if cursor + 2 > payload.len() {
                break;
            }
            let run = u16::from_le_bytes([payload[cursor], payload[cursor + 1]]) as usize;
            cursor += 2;
            for _ in 0..run {
                if px_idx >= num_pixels {
                    break;
                }
                let pred = spatial_med_pred_at(&out, width, px_idx);
                out.extend_from_slice(&pred);
                px_idx += 1;
            }
        } else if tag <= 0x3F {
            let px = running_cache[tag as usize];
            out.extend_from_slice(&px);
            px_idx += 1;
        } else {
            let pred = spatial_med_pred_at(&out, width, px_idx);
            let px = decode_residual_pixel(tag, payload, &mut cursor, pred);
            running_cache[qoi_color_hash(px)] = px;
            out.extend_from_slice(&px);
            px_idx += 1;
        }
    }

    out.resize(num_pixels * 4, 0);
    out
}

#[inline]
fn spatial_med_pred_at(rgba: &[u8], width: usize, px_idx: usize) -> [u8; 4] {
    let x = px_idx % width;
    let y = px_idx / width;
    if y == 0 && x == 0 {
        [0, 0, 0, 255]
    } else if y == 0 {
        let w = (px_idx - 1) * 4;
        [rgba[w], rgba[w + 1], rgba[w + 2], rgba[w + 3]]
    } else if x == 0 {
        let n = (px_idx - width) * 4;
        [rgba[n], rgba[n + 1], rgba[n + 2], rgba[n + 3]]
    } else {
        let w = (px_idx - 1) * 4;
        let n = (px_idx - width) * 4;
        let nw = (px_idx - width - 1) * 4;
        [
            med_predict(rgba[n], rgba[w], rgba[nw]),
            med_predict(rgba[n + 1], rgba[w + 1], rgba[nw + 1]),
            med_predict(rgba[n + 2], rgba[w + 2], rgba[nw + 2]),
            med_predict(rgba[n + 3], rgba[w + 3], rgba[nw + 3]),
        ]
    }
}

#[inline]
fn encode_residual_pixel(out: &mut Vec<u8>, curr: [u8; 4], pred: [u8; 4]) {
    let dr = curr[0].wrapping_sub(pred[0]) as i8;
    let dg = curr[1].wrapping_sub(pred[1]) as i8;
    let db = curr[2].wrapping_sub(pred[2]) as i8;
    let da = curr[3].wrapping_sub(pred[3]) as i8;

    let dr_dg = dr.wrapping_sub(dg);
    let db_dg = db.wrapping_sub(dg);

    if da == 0 && (-2..=1).contains(&dg) && (-2..=1).contains(&dr_dg) && (-2..=1).contains(&db_dg) {
        let byte =
            0x40 | (((dg + 2) as u8) << 4) | (((dr_dg + 2) as u8) << 2) | ((db_dg + 2) as u8);
        out.push(byte);
    } else if da == 0
        && (-32..=31).contains(&dg)
        && (-8..=7).contains(&dr_dg)
        && (-8..=7).contains(&db_dg)
    {
        out.push(0x80 | ((dg + 32) as u8));
        out.push((((dr_dg + 8) as u8) << 4) | ((db_dg + 8) as u8));
    } else {
        out.push(0xFF);
        out.extend_from_slice(&curr);
    }
}

#[inline]
fn decode_residual_pixel(tag: u8, payload: &[u8], cursor: &mut usize, pred: [u8; 4]) -> [u8; 4] {
    if (0x40..=0x7F).contains(&tag) {
        let dg = (((tag >> 4) & 0x03) as i8) - 2;
        let dr_dg = (((tag >> 2) & 0x03) as i8) - 2;
        let db_dg = ((tag & 0x03) as i8) - 2;
        let dr = dr_dg.wrapping_add(dg);
        let db = db_dg.wrapping_add(dg);
        [
            pred[0].wrapping_add(dr as u8),
            pred[1].wrapping_add(dg as u8),
            pred[2].wrapping_add(db as u8),
            pred[3],
        ]
    } else if (0x80..=0xBF).contains(&tag) {
        if *cursor >= payload.len() {
            return pred;
        }
        let b2 = payload[*cursor];
        *cursor += 1;
        let dg = ((tag & 0x3F) as i8) - 32;
        let dr_dg = ((b2 >> 4) as i8) - 8;
        let db_dg = ((b2 & 0x0F) as i8) - 8;
        let dr = dr_dg.wrapping_add(dg);
        let db = db_dg.wrapping_add(dg);
        [
            pred[0].wrapping_add(dr as u8),
            pred[1].wrapping_add(dg as u8),
            pred[2].wrapping_add(db as u8),
            pred[3],
        ]
    } else if *cursor + 4 <= payload.len() {
        let px = [
            payload[*cursor],
            payload[*cursor + 1],
            payload[*cursor + 2],
            payload[*cursor + 3],
        ];
        *cursor += 4;
        px
    } else {
        pred
    }
}
