//! Comprehensive Unit Tests for the State-of-the-Art Screen-Content GUI Video Codec.

use alloc::vec;

use super::*;

#[test]
fn test_ycocgr_lossless_bit_exact_roundtrip_across_rgb_corners() {
    let corners = [
        [0u8, 0, 0, 255],
        [255, 255, 255, 255],
        [255, 0, 0, 255],
        [0, 255, 0, 255],
        [0, 0, 255, 255],
        [255, 255, 0, 128],
        [0, 255, 255, 64],
        [255, 0, 255, 0],
        [37, 149, 211, 255],
        [192, 43, 88, 200],
    ];
    for &px in &corners {
        let ycocg = rgba_to_ycocgr(px, 0);
        let decoded = ycocgr_to_rgba(ycocg, 0);
        assert_eq!(decoded, px, "YCoCg-R lossless roundtrip failed for {px:?}");
    }
}

#[test]
fn test_static_frame_emits_zero_tile_deltas_skip() {
    let mut encoder = GuiStreamEncoder::new(512, 512, QualityProfile::Lossless);
    let mut decoder = GuiStreamDecoder::new(512, 512);
    let frame = vec![42u8; 512 * 512 * 4];

    let pkt1 = encoder.encode_frame(&frame);
    assert_eq!(pkt1.tiles.len(), 64);
    assert_eq!(decoder.decode_frame(&pkt1), &frame[..]);

    // Second identical frame emits 0 tiles (all 64 tiles skipped)
    let pkt2 = encoder.encode_frame(&frame);
    assert_eq!(pkt2.tiles.len(), 0);
    assert_eq!(encoder.stats.skipped_tiles, 64);
    assert_eq!(decoder.decode_frame(&pkt2), &frame[..]);
}

#[test]
fn test_rotary_knob_needle_update_uses_temporal_delta_under_5_percent_bandwidth() {
    let width = 512usize;
    let height = 512usize;
    let raw_frame_bytes = width * height * 4;
    let mut encoder = GuiStreamEncoder::new(width, height, QualityProfile::Lossless);
    let mut decoder = GuiStreamDecoder::new(width, height);

    // Rich continuous-gradient UI background (> 16 colors per tile)
    let mut frame = vec![0u8; raw_frame_bytes];
    for y in 0..height {
        for x in 0..width {
            let idx = (y * width + x) * 4;
            frame[idx] = ((x * 3 + y) & 0xFF) as u8;
            frame[idx + 1] = ((x + y * 5) & 0xFF) as u8;
            frame[idx + 2] = ((x ^ y) & 0xFF) as u8;
            frame[idx + 3] = 255;
        }
    }

    let pkt1 = encoder.encode_frame(&frame);
    assert_eq!(decoder.decode_frame(&pkt1), &frame[..]);

    // Turn rotary knob needle inside tile (tile_x = 2, tile_y = 2) -> draw a 16-pixel indicator arc
    let base_x = 2 * 64 + 20;
    let base_y = 2 * 64 + 20;
    for step in 0..16 {
        let px = base_x + step;
        let py = base_y + (step / 2);
        let idx = (py * width + px) * 4;
        frame[idx] = 250;
        frame[idx + 1] = 180;
        frame[idx + 2] = 40;
    }

    let pkt2 = encoder.encode_frame(&frame);
    assert_eq!(
        pkt2.tiles.len(),
        1,
        "Only the rotary knob tile should be dirty"
    );
    assert_eq!(pkt2.tiles[0].coding_mode, TileCodingMode::TemporalDelta);

    let wire_bytes = pkt2.wire_byte_size();
    assert!(
        wire_bytes < raw_frame_bytes / 20,
        "Rotary knob delta wire size ({wire_bytes} B) must be < 5% of raw frame ({raw_frame_bytes} B)"
    );

    let reconstructed = decoder.decode_frame(&pkt2);
    assert_eq!(reconstructed, &frame[..]);
}

#[test]
fn test_ui_state_toggle_a_to_b_to_a_triggers_cache_hit() {
    let width = 128usize;
    let height = 128usize;
    let mut encoder = GuiStreamEncoder::new(width, height, QualityProfile::Lossless);
    let mut decoder = GuiStreamDecoder::new(width, height);

    let mut state_a = vec![0u8; width * height * 4];
    let mut state_b = vec![0u8; width * height * 4];
    for i in 0..(width * height) {
        state_a[i * 4] = (i & 0xFF) as u8;
        state_a[i * 4 + 1] = 40;
        state_a[i * 4 + 2] = 90;
        state_a[i * 4 + 3] = 255;

        state_b[i * 4] = 200;
        state_b[i * 4 + 1] = ((i * 7) & 0xFF) as u8;
        state_b[i * 4 + 2] = 30;
        state_b[i * 4 + 3] = 255;
    }

    // 1. Encode State A
    let pkt_a1 = encoder.encode_frame(&state_a);
    assert_eq!(decoder.decode_frame(&pkt_a1), &state_a[..]);

    // 2. Toggle to State B (popup menu open)
    let pkt_b = encoder.encode_frame(&state_b);
    assert_eq!(decoder.decode_frame(&pkt_b), &state_b[..]);

    // 3. Toggle back to State A (popup menu closed) -> all 4 tiles must be 1-byte CacheHits!
    let pkt_a2 = encoder.encode_frame(&state_a);
    assert_eq!(pkt_a2.tiles.len(), 4);
    for tile in &pkt_a2.tiles {
        assert!(
            matches!(tile.coding_mode, TileCodingMode::CacheHit { .. }),
            "Expected CacheHit on return to State A, got {:?}",
            tile.coding_mode
        );
        assert_eq!(tile.compressed_payload.len(), 0);
    }
    assert_eq!(pkt_a2.wire_byte_size(), 4); // 1 byte per tile!
    assert_eq!(decoder.decode_frame(&pkt_a2), &state_a[..]);
}

#[test]
fn test_scrolling_ui_region_triggers_motion_compensated_coding() {
    let width = 192usize;
    let height = 192usize;
    let mut encoder = GuiStreamEncoder::new(width, height, QualityProfile::Lossless);
    let mut decoder = GuiStreamDecoder::new(width, height);

    // Synthesize a rich non-repeating 2D pattern in frame 0
    let pattern_at = |x: isize, y: isize| -> [u8; 4] {
        let ux = x.rem_euclid(512) as u32;
        let uy = y.rem_euclid(512) as u32;
        let r = ((ux.wrapping_mul(37) ^ uy.wrapping_mul(13)) & 0xFF) as u8;
        let g = ((ux.wrapping_mul(19).wrapping_add(uy.wrapping_mul(53))) & 0xFF) as u8;
        let b = ((ux.wrapping_mul(71) ^ uy.wrapping_mul(29)) & 0xFF) as u8;
        [r, g, b, 255]
    };

    let mut frame0 = vec![0u8; width * height * 4];
    for y in 0..height {
        for x in 0..width {
            let idx = (y * width + x) * 4;
            frame0[idx..idx + 4].copy_from_slice(&pattern_at(x as isize, y as isize));
        }
    }

    let pkt0 = encoder.encode_frame(&frame0);
    assert_eq!(decoder.decode_frame(&pkt0), &frame0[..]);

    // Scroll the entire canvas by (dx = +6, dy = -4) in frame 1:
    // pixel at (x, y) in frame1 came from (x - 6, y - (-4)) = (x - 6, y + 4) in frame0
    let dx = 6isize;
    let dy = -4isize;
    let mut frame1 = vec![0u8; width * height * 4];
    for y in 0..height {
        for x in 0..width {
            let idx = (y * width + x) * 4;
            frame1[idx..idx + 4].copy_from_slice(&pattern_at(x as isize - dx, y as isize - dy));
        }
    }

    let pkt1 = encoder.encode_frame(&frame1);
    // Center tile (tile_x = 1, tile_y = 1) has full interior margin in frame0 -> exact (dx = 6, dy = -4) match!
    let center_tile = pkt1
        .tiles
        .iter()
        .find(|t| t.tile_x == 1 && t.tile_y == 1)
        .expect("center tile must be present");
    assert_eq!(
        center_tile.coding_mode,
        TileCodingMode::MotionCompensated { dx: 6, dy: -4 }
    );
    assert_eq!(decoder.decode_frame(&pkt1), &frame1[..]);
}

#[test]
fn test_flat_ui_panel_with_4_colors_selects_palette_mode() {
    let width = 64usize;
    let height = 64usize;
    let mut encoder = GuiStreamEncoder::new(width, height, QualityProfile::Lossless);
    let mut decoder = GuiStreamDecoder::new(width, height);

    let colors = [
        [24u8, 26, 31, 255],
        [45, 50, 62, 255],
        [0, 210, 180, 255],
        [240, 244, 248, 255],
    ];
    let mut frame = vec![0u8; width * height * 4];
    for y in 0..height {
        for x in 0..width {
            let c_idx = ((y / 16) + (x / 32)) % 4;
            let idx = (y * width + x) * 4;
            frame[idx..idx + 4].copy_from_slice(&colors[c_idx]);
        }
    }

    let pkt = encoder.encode_frame(&frame);
    assert_eq!(pkt.tiles.len(), 1);
    assert_eq!(
        pkt.tiles[0].coding_mode,
        TileCodingMode::Palette { palette_len: 4 }
    );
    assert!(
        pkt.tiles[0].compressed_payload.len() < (width * height * 4) / 10,
        "4-color flat UI panel must compress to < 10% of raw size"
    );
    assert_eq!(decoder.decode_frame(&pkt), &frame[..]);
}

#[test]
fn test_gui_codec_rotary_knob_sweep_cache_hit_motion_and_palette_roundtrip() {
    let width = 192usize;
    let height = 192usize;
    let mut encoder = GuiStreamEncoder::new(width, height, QualityProfile::Lossless);
    let mut decoder = GuiStreamDecoder::new(width, height);

    let pattern_at = |x: isize, y: isize| -> [u8; 4] {
        // Tile (0, 0): 4-color flat UI panel -> Palette
        if x < 64 && y < 64 {
            let palette = [
                [20u8, 22, 28, 255],
                [48, 54, 66, 255],
                [0, 200, 170, 255],
                [235, 240, 245, 255],
            ];
            return palette[((x as usize / 16) + (y as usize / 16)) % 4];
        }
        let ux = x.rem_euclid(512) as u32;
        let uy = y.rem_euclid(512) as u32;
        let r = ((ux.wrapping_mul(37) ^ uy.wrapping_mul(13)) & 0xFF) as u8;
        let g = ((ux.wrapping_mul(19).wrapping_add(uy.wrapping_mul(53))) & 0xFF) as u8;
        let b = ((ux.wrapping_mul(71) ^ uy.wrapping_mul(29)) & 0xFF) as u8;
        [r, g, b, 255]
    };

    // Frame 0: Keyframe with Palette tile at (0, 0) and rich gradient tiles elsewhere
    let mut frame0 = vec![0u8; width * height * 4];
    for y in 0..height {
        for x in 0..width {
            let idx = (y * width + x) * 4;
            frame0[idx..idx + 4].copy_from_slice(&pattern_at(x as isize, y as isize));
        }
    }
    let pkt0 = encoder.encode_frame(&frame0);
    let tile_00 = pkt0
        .tiles
        .iter()
        .find(|t| t.tile_x == 0 && t.tile_y == 0)
        .expect("tile (0,0) present");
    assert_eq!(
        tile_00.coding_mode,
        TileCodingMode::Palette { palette_len: 4 }
    );
    assert_eq!(decoder.decode_frame(&pkt0), &frame0[..]);

    // Frame 1: Sweep rotary knob needle in tile (2, 0) -> TemporalDelta
    let mut frame1 = frame0.clone();
    for step in 0..12 {
        let px = 2 * 64 + 16 + step;
        let py = 16 + (step / 2);
        let idx = (py * width + px) * 4;
        frame1[idx..idx + 4].copy_from_slice(&[255, 190, 40, 255]);
    }
    let pkt1 = encoder.encode_frame(&frame1);
    assert_eq!(pkt1.tiles.len(), 1);
    assert_eq!(pkt1.tiles[0].coding_mode, TileCodingMode::TemporalDelta);
    assert_eq!(decoder.decode_frame(&pkt1), &frame1[..]);

    // Frame 2: Revert knob back to Frame 0 -> 1-byte CacheHit!
    let pkt2 = encoder.encode_frame(&frame0);
    assert_eq!(pkt2.tiles.len(), 1);
    assert!(matches!(
        pkt2.tiles[0].coding_mode,
        TileCodingMode::CacheHit { .. }
    ));
    assert_eq!(pkt2.wire_byte_size(), 1);
    assert_eq!(decoder.decode_frame(&pkt2), &frame0[..]);

    // Frame 3: Scroll interior region by (dx = 4, dy = -2) -> MotionCompensated on center tile (1, 1)
    let mut frame3 = frame0.clone();
    for y in 64..128 {
        for x in 64..128 {
            let idx = (y * width + x) * 4;
            frame3[idx..idx + 4].copy_from_slice(&pattern_at(x as isize - 4, y as isize + 2));
        }
    }
    let pkt3 = encoder.encode_frame(&frame3);
    assert_eq!(pkt3.tiles.len(), 1);
    assert_eq!(
        pkt3.tiles[0].coding_mode,
        TileCodingMode::MotionCompensated { dx: 4, dy: -2 }
    );
    assert_eq!(decoder.decode_frame(&pkt3), &frame3[..]);
}
