//! State-of-the-Art Screen-Content GUI Video Stream Codec (`no_std` + `wasm32` compatible).
//!
//! Combines 5 orthogonal screen-content coding techniques tailored for 60 FPS VST3/CLAP GUIs:
//! 1. **64-bit FNV-1a Tile Hashing & `TileCodingMode::Skip`** (`0` bytes for static tiles).
//! 2. **256-Slot Content-Addressed Tile Ring Cache (`TileCodingMode::CacheHit`)** (`1` byte when
//!    toggling tabs, closing popup menus, or returning meters/buttons to a prior state).
//! 3. **2D Diamond-Search Motion Estimation (`TileCodingMode::MotionCompensated`)** over `[-16, +16]^2`
//!    for scrolling preset browsers, moving EQ nodes, and sliding wavetables.
//! 4. **AV1-SCC Palette Coding (`TileCodingMode::Palette`)** for flat UI panels and text (`<= 16` colors).
//! 5. **Temporal `YCoCg-R` Residual + QOI 64-Slot Running Color Cache (`TileCodingMode::TemporalDelta`)**
//!    and **LOCO-I / JPEG-LS Median Edge Detector (`TileCodingMode::IntraKeyframe`)**.

pub mod color_space;
pub mod motion_and_cache;
pub mod predictors;

#[cfg(test)]
mod tests;

use alloc::vec::Vec;

pub use color_space::{YCoCgRAlpha, quantize_rgba_ycocgr, rgba_to_ycocgr, ycocgr_to_rgba};
pub use motion_and_cache::{
    CachedTileEntry, FrameBufferView, MAX_MOTION_DISPLACEMENT, TILE_CACHE_SLOTS, TileLruCache,
    TileRect, extract_motion_patch, find_best_motion_vector, hash_tile_rgba,
};
pub use predictors::{
    MAX_PALETTE_COLORS, decode_intra_med_tile, decode_palette_tile, decode_temporal_delta,
    encode_intra_med_tile, encode_temporal_delta, med_predict, qoi_color_hash,
    try_encode_palette_tile,
};
use serde::{Deserialize, Serialize};

/// Dimension in pixels of each square screen-content coding tile (`64x64`).
pub const DIRTY_TILE_SIZE: usize = 64;

/// Quality profile for remote VST GUI video streaming.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum QualityProfile {
    /// 100% bit-exact lossless RGBA8 reconstruction (`quant_shift == 0`).
    #[default]
    Lossless,
    /// Perceptual near-lossless `YCoCg-R` chroma/luma dead-zone quantization for
    /// high-motion 3D spectrograms over constrained cellular links.
    PerceptualNearLossless { quant_shift: u8 },
}

impl QualityProfile {
    #[inline]
    #[must_use]
    pub const fn quant_shift(self) -> u8 {
        match self {
            Self::Lossless => 0,
            Self::PerceptualNearLossless { quant_shift } => quant_shift,
        }
    }
}

/// Per-tile coding mode selected by the rate-distortion / screen-content analyzer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TileCodingMode {
    /// Tile is identical to the previous frame (`0` bytes transmitted).
    Skip,
    /// Tile matches slot `0..=255` in the synchronized 256-slot content-addressed ring cache.
    CacheHit { slot: u8 },
    /// AV1-SCC style palette table (`1..=16` unique RGBA8 colors) + indexed runs.
    Palette { palette_len: u8 },
    /// Motion-compensated temporal residual displaced by `(dx, dy)` in `[-16, +16]^2`.
    MotionCompensated { dx: i8, dy: i8 },
    /// Zero-motion temporal residual + 64-slot QOI running color cache + luma/chroma diffs.
    TemporalDelta,
    /// Spatial intra keyframe coded with LOCO-I / JPEG-LS Median Edge Detector (`med_predict`).
    IntraKeyframe,
}

/// Telemetry counters for encoded GUI video frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct GuiStreamStats {
    pub frames_encoded: u64,
    pub skipped_tiles: u64,
    pub cache_hit_tiles: u64,
    pub palette_tiles: u64,
    pub motion_tiles: u64,
    pub temporal_delta_tiles: u64,
    pub intra_keyframe_tiles: u64,
    pub raw_bytes_total: u64,
    pub compressed_bytes_total: u64,
}

/// Compressed or raw delta for a single modified $64 \times 64$ RGBA8 tile of a remote VST GUI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuiTileDelta {
    /// Horizontal tile grid index (`pixel_x / 64`).
    pub tile_x: u16,
    /// Vertical tile grid index (`pixel_y / 64`).
    pub tile_y: u16,
    /// Width of this tile in pixels (`<= 64`).
    pub width: u16,
    /// Height of this tile in pixels (`<= 64`).
    pub height: u16,
    /// 64-bit FNV-1a content hash of the RGBA8 tile bytes.
    pub content_hash: u64,
    /// Coding mode selected for this tile.
    pub coding_mode: TileCodingMode,
    /// Compressed bitstream payload for the tile.
    pub compressed_payload: Vec<u8>,
    /// Raw RGBA8 pixel bytes (`width * height * 4`) retained for direct inspection/compatibility.
    pub rgba_bytes: Vec<u8>,
}

impl GuiTileDelta {
    /// Compresses `self.rgba_bytes` using the best intra screen-content mode (`Palette` or `IntraKeyframe`)
    /// so uniform/UI tiles compress to `< 25%` of raw `64 * 64 * 4 = 16,384` bytes.
    #[must_use]
    pub fn compress_tile_rgba(&self) -> Vec<u8> {
        let tw = self.width as usize;
        let th = self.height as usize;
        let mut out = Vec::new();
        if let Some((pal_len, pal_bytes)) = try_encode_palette_tile(&self.rgba_bytes) {
            let med_bytes = encode_intra_med_tile(&self.rgba_bytes, tw, th);
            if pal_bytes.len() <= med_bytes.len() {
                out.push(pal_len);
                out.extend_from_slice(&pal_bytes);
                return out;
            }
        }
        out.push(0); // 0 indicates LOCO-I / JPEG-LS MED intra stream
        out.extend_from_slice(&encode_intra_med_tile(&self.rgba_bytes, tw, th));
        out
    }

    /// Decompresses a standalone compressed tile buffer produced by `compress_tile_rgba`
    /// back into bit-exact RGBA8 pixels (`width * height * 4` bytes).
    #[must_use]
    pub fn decompress_tile_rgba(&self, compressed: &[u8]) -> Vec<u8> {
        let tw = self.width as usize;
        let th = self.height as usize;
        if compressed.is_empty() {
            return alloc::vec![0u8; tw * th * 4];
        }
        let mode_tag = compressed[0];
        if mode_tag == 0 {
            decode_intra_med_tile(&compressed[1..], tw, th)
        } else {
            decode_palette_tile(mode_tag, &compressed[1..], tw * th)
        }
    }
}

/// Complete compressed GUI video frame packet containing only non-skipped tile deltas.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuiFramePacket {
    pub frame_sequence: u64,
    pub width: u16,
    pub height: u16,
    pub quality: QualityProfile,
    pub tiles: Vec<GuiTileDelta>,
}

impl GuiFramePacket {
    /// Total wire byte size of all encoded tiles in this frame (1-byte mode header + payload per tile).
    #[must_use]
    pub fn wire_byte_size(&self) -> usize {
        self.tiles
            .iter()
            .map(|t| 1 + t.compressed_payload.len())
            .sum()
    }
}

/// Host-side 60 FPS state-of-the-art screen-content GUI video encoder.
#[derive(Debug, Clone)]
pub struct GuiStreamEncoder {
    pub width: usize,
    pub height: usize,
    pub tiles_x: usize,
    pub tiles_y: usize,
    pub quality: QualityProfile,
    pub stats: GuiStreamStats,
    has_prev_frame: bool,
    prev_frame: Vec<u8>,
    scratch_frame: Vec<u8>,
    tile_scratch: Vec<u8>,
    prev_hashes: Vec<u64>,
    tile_cache: TileLruCache,
}

impl GuiStreamEncoder {
    /// Creates a new `GuiStreamEncoder` for a framebuffer of dimensions `width x height`.
    #[must_use]
    pub fn new(width: usize, height: usize, quality: QualityProfile) -> Self {
        let tiles_x = width.div_ceil(DIRTY_TILE_SIZE);
        let tiles_y = height.div_ceil(DIRTY_TILE_SIZE);
        let frame_bytes = width * height * 4;
        Self {
            width,
            height,
            tiles_x,
            tiles_y,
            quality,
            stats: GuiStreamStats::default(),
            has_prev_frame: false,
            prev_frame: alloc::vec![0u8; frame_bytes],
            scratch_frame: alloc::vec![0u8; frame_bytes],
            tile_scratch: Vec::with_capacity(DIRTY_TILE_SIZE * DIRTY_TILE_SIZE * 4),
            prev_hashes: alloc::vec![0u64; tiles_x * tiles_y],
            tile_cache: TileLruCache::new(),
        }
    }

    /// Encodes a full `rgba_frame` (`width * height * 4` bytes) into a compact `GuiFramePacket`.
    pub fn encode_frame(&mut self, rgba_frame: &[u8]) -> GuiFramePacket {
        let expected_len = self.width * self.height * 4;
        if rgba_frame.len() < expected_len {
            return GuiFramePacket {
                frame_sequence: self.stats.frames_encoded,
                width: self.width as u16,
                height: self.height as u16,
                quality: self.quality,
                tiles: Vec::new(),
            };
        }

        let quant_shift = self.quality.quant_shift();
        let mut tiles = Vec::new();
        self.scratch_frame.copy_from_slice(&self.prev_frame);

        for ty in 0..self.tiles_y {
            let y0 = ty * DIRTY_TILE_SIZE;
            let th = (self.height - y0).min(DIRTY_TILE_SIZE);
            for tx in 0..self.tiles_x {
                let x0 = tx * DIRTY_TILE_SIZE;
                let tw = (self.width - x0).min(DIRTY_TILE_SIZE);

                self.tile_scratch.clear();
                for row in 0..th {
                    let row_start = ((y0 + row) * self.width + x0) * 4;
                    for col in 0..tw {
                        let px_idx = row_start + col * 4;
                        let raw_px = [
                            rgba_frame[px_idx],
                            rgba_frame[px_idx + 1],
                            rgba_frame[px_idx + 2],
                            rgba_frame[px_idx + 3],
                        ];
                        let q_px = quantize_rgba_ycocgr(raw_px, quant_shift);
                        self.tile_scratch.extend_from_slice(&q_px);
                    }
                }

                let hash = hash_tile_rgba(&self.tile_scratch);
                let tile_idx = ty * self.tiles_x + tx;
                self.stats.raw_bytes_total += (tw * th * 4) as u64;

                // 1. Check for unchanged tile (Skip) — zero heap allocations!
                if self.has_prev_frame && self.prev_hashes[tile_idx] == hash {
                    self.stats.skipped_tiles += 1;
                    continue;
                }
                self.prev_hashes[tile_idx] = hash;

                // Write updated tile into pre-allocated scratch reference framebuffer
                for row in 0..th {
                    let dst_start = ((y0 + row) * self.width + x0) * 4;
                    let src_start = row * tw * 4;
                    self.scratch_frame[dst_start..dst_start + tw * 4]
                        .copy_from_slice(&self.tile_scratch[src_start..src_start + tw * 4]);
                }

                // 2. Check 256-slot content-addressed LRU ring cache (CacheHit)
                if let Some(slot) =
                    self.tile_cache
                        .find_slot(hash, tw as u16, th as u16, &self.tile_scratch)
                {
                    self.stats.cache_hit_tiles += 1;
                    self.stats.compressed_bytes_total += 1;
                    tiles.push(GuiTileDelta {
                        tile_x: tx as u16,
                        tile_y: ty as u16,
                        width: tw as u16,
                        height: th as u16,
                        content_hash: hash,
                        coding_mode: TileCodingMode::CacheHit { slot },
                        compressed_payload: Vec::new(),
                        rgba_bytes: self.tile_scratch.clone(),
                    });
                    continue;
                }

                // 3. Evaluate spatial and temporal predictors to pick optimal mode
                let prev_view = self.has_prev_frame.then_some(FrameBufferView {
                    rgba: &self.prev_frame,
                    width_px: self.width,
                    height_px: self.height,
                });
                let tile_rect = TileRect {
                    x0,
                    y0,
                    width_px: tw,
                    height_px: th,
                };
                let (coding_mode, compressed_payload) =
                    Self::select_best_tile_mode(prev_view, tile_rect, &self.tile_scratch);

                match coding_mode {
                    TileCodingMode::Palette { .. } => self.stats.palette_tiles += 1,
                    TileCodingMode::MotionCompensated { .. } => self.stats.motion_tiles += 1,
                    TileCodingMode::TemporalDelta => self.stats.temporal_delta_tiles += 1,
                    TileCodingMode::IntraKeyframe => self.stats.intra_keyframe_tiles += 1,
                    TileCodingMode::Skip | TileCodingMode::CacheHit { .. } => {}
                }

                let tile_rgba = self.tile_scratch.clone();
                self.stats.compressed_bytes_total += (1 + compressed_payload.len()) as u64;
                self.tile_cache
                    .insert(hash, tw as u16, th as u16, tile_rgba.clone());

                tiles.push(GuiTileDelta {
                    tile_x: tx as u16,
                    tile_y: ty as u16,
                    width: tw as u16,
                    height: th as u16,
                    content_hash: hash,
                    coding_mode,
                    compressed_payload,
                    rgba_bytes: tile_rgba,
                });
            }
        }

        core::mem::swap(&mut self.prev_frame, &mut self.scratch_frame);
        self.has_prev_frame = true;
        self.stats.frames_encoded += 1;

        GuiFramePacket {
            frame_sequence: self.stats.frames_encoded,
            width: self.width as u16,
            height: self.height as u16,
            quality: self.quality,
            tiles,
        }
    }

    fn select_best_tile_mode(
        prev_frame: Option<FrameBufferView<'_>>,
        tile: TileRect,
        tile_rgba: &[u8],
    ) -> (TileCodingMode, Vec<u8>) {
        let (mut best_mode, mut best_bytes) =
            if let Some((pal_len, pal_bytes)) = try_encode_palette_tile(tile_rgba) {
                (
                    TileCodingMode::Palette {
                        palette_len: pal_len,
                    },
                    pal_bytes,
                )
            } else {
                (
                    TileCodingMode::IntraKeyframe,
                    encode_intra_med_tile(tile_rgba, tile.width_px, tile.height_px),
                )
            };

        if let Some(prev_view) = prev_frame {
            let static_ref = extract_motion_patch(prev_view, tile, 0, 0);
            let temporal_bytes = encode_temporal_delta(tile_rgba, &static_ref);
            if temporal_bytes.len() < best_bytes.len() {
                best_mode = TileCodingMode::TemporalDelta;
                best_bytes = temporal_bytes;
            }

            let (dx, dy, motion_sad, zero_sad) =
                find_best_motion_vector(prev_view, tile, tile_rgba);
            if (dx != 0 || dy != 0) && motion_sad * 2 < zero_sad {
                let motion_ref = extract_motion_patch(prev_view, tile, dx, dy);
                let motion_bytes = encode_temporal_delta(tile_rgba, &motion_ref);
                if motion_bytes.len() <= best_bytes.len() {
                    best_mode = TileCodingMode::MotionCompensated { dx, dy };
                    best_bytes = motion_bytes;
                }
            }
        }

        (best_mode, best_bytes)
    }
}

/// Client-side 60 FPS screen-content GUI video decoder reconstructing the RGBA8 framebuffer.
#[derive(Debug, Clone)]
pub struct GuiStreamDecoder {
    pub width: usize,
    pub height: usize,
    pub framebuffer: Vec<u8>,
    scratch_frame: Vec<u8>,
    tile_cache: TileLruCache,
}

impl GuiStreamDecoder {
    #[must_use]
    pub fn new(width: usize, height: usize) -> Self {
        let frame_bytes = width * height * 4;
        Self {
            width,
            height,
            framebuffer: alloc::vec![0u8; frame_bytes],
            scratch_frame: alloc::vec![0u8; frame_bytes],
            tile_cache: TileLruCache::new(),
        }
    }

    /// Applies an incoming `GuiFramePacket` to the decoder's `framebuffer` and returns a slice to it.
    pub fn decode_frame(&mut self, packet: &GuiFramePacket) -> &[u8] {
        if packet.tiles.is_empty() {
            return &self.framebuffer;
        }
        self.scratch_frame.copy_from_slice(&self.framebuffer);

        for tile in &packet.tiles {
            let x0 = (tile.tile_x as usize) * DIRTY_TILE_SIZE;
            let y0 = (tile.tile_y as usize) * DIRTY_TILE_SIZE;
            let tw = tile.width as usize;
            let th = tile.height as usize;
            let num_pixels = tw * th;

            let decoded_rgba = match tile.coding_mode {
                TileCodingMode::Skip => continue,
                TileCodingMode::CacheHit { slot } => {
                    if let Some(entry) = self.tile_cache.get(slot) {
                        entry.rgba_bytes.clone()
                    } else {
                        alloc::vec![0u8; num_pixels * 4]
                    }
                }
                TileCodingMode::Palette { palette_len } => {
                    let bytes =
                        decode_palette_tile(palette_len, &tile.compressed_payload, num_pixels);
                    self.tile_cache.insert(
                        tile.content_hash,
                        tile.width,
                        tile.height,
                        bytes.clone(),
                    );
                    bytes
                }
                TileCodingMode::TemporalDelta => {
                    let ref_patch = extract_motion_patch(
                        FrameBufferView {
                            rgba: &self.scratch_frame,
                            width_px: self.width,
                            height_px: self.height,
                        },
                        TileRect {
                            x0,
                            y0,
                            width_px: tw,
                            height_px: th,
                        },
                        0,
                        0,
                    );
                    let bytes =
                        decode_temporal_delta(&tile.compressed_payload, &ref_patch, num_pixels);
                    self.tile_cache.insert(
                        tile.content_hash,
                        tile.width,
                        tile.height,
                        bytes.clone(),
                    );
                    bytes
                }
                TileCodingMode::MotionCompensated { dx, dy } => {
                    let ref_patch = extract_motion_patch(
                        FrameBufferView {
                            rgba: &self.scratch_frame,
                            width_px: self.width,
                            height_px: self.height,
                        },
                        TileRect {
                            x0,
                            y0,
                            width_px: tw,
                            height_px: th,
                        },
                        dx,
                        dy,
                    );
                    let bytes =
                        decode_temporal_delta(&tile.compressed_payload, &ref_patch, num_pixels);
                    self.tile_cache.insert(
                        tile.content_hash,
                        tile.width,
                        tile.height,
                        bytes.clone(),
                    );
                    bytes
                }
                TileCodingMode::IntraKeyframe => {
                    let bytes = decode_intra_med_tile(&tile.compressed_payload, tw, th);
                    self.tile_cache.insert(
                        tile.content_hash,
                        tile.width,
                        tile.height,
                        bytes.clone(),
                    );
                    bytes
                }
            };

            for row in 0..th {
                let dst_start = ((y0 + row) * self.width + x0) * 4;
                let src_start = row * tw * 4;
                if dst_start + tw * 4 <= self.framebuffer.len()
                    && src_start + tw * 4 <= decoded_rgba.len()
                {
                    self.framebuffer[dst_start..dst_start + tw * 4]
                        .copy_from_slice(&decoded_rgba[src_start..src_start + tw * 4]);
                }
            }
        }

        &self.framebuffer
    }
}

/// Thin compatibility wrapper around `GuiStreamEncoder` for callers using `DirtyTileFrameDifferencer`.
#[derive(Debug, Clone)]
pub struct DirtyTileFrameDifferencer {
    pub width: usize,
    pub height: usize,
    pub tiles_x: usize,
    pub tiles_y: usize,
    encoder: GuiStreamEncoder,
}

impl DirtyTileFrameDifferencer {
    #[must_use]
    pub fn new(width: usize, height: usize) -> Self {
        let encoder = GuiStreamEncoder::new(width, height, QualityProfile::Lossless);
        Self {
            width,
            height,
            tiles_x: encoder.tiles_x,
            tiles_y: encoder.tiles_y,
            encoder,
        }
    }

    pub fn compute_dirty_tiles(&mut self, rgba_frame: &[u8]) -> Vec<GuiTileDelta> {
        self.encoder.encode_frame(rgba_frame).tiles
    }
}

/// Maps local pointer coordinates `(local_x, local_y)` inside a letterboxed container
/// `(widget_w, widget_h)` to the plugin's native `ViewRect` `(native_w, native_h)`.
#[must_use]
pub fn map_letterboxed_gui_coords(
    local_x: f32,
    local_y: f32,
    widget_w: f32,
    widget_h: f32,
    native_w: u32,
    native_h: u32,
) -> (u32, u32) {
    if widget_w <= 1.0 || widget_h <= 1.0 || native_w == 0 || native_h == 0 {
        return (0, 0);
    }
    let nw = native_w as f32;
    let nh = native_h as f32;
    let scale = (widget_w / nw).min(widget_h / nh).max(1e-6);
    let drawn_w = nw * scale;
    let drawn_h = nh * scale;
    let offset_x = (widget_w - drawn_w) * 0.5;
    let offset_y = (widget_h - drawn_h) * 0.5;

    let norm_x = ((local_x - offset_x) / drawn_w).clamp(0.0, 1.0);
    let norm_y = ((local_y - offset_y) / drawn_h).clamp(0.0, 1.0);
    let px = ((norm_x * nw) as u32).min(native_w.saturating_sub(1));
    let py = ((norm_y * nh) as u32).min(native_h.saturating_sub(1));
    (px, py)
}

/// Arbitrates concurrent multi-user mouse/touch drags on a shared remote VST GUI so one
/// collaborator's active drag gesture cannot be hijacked by another peer's hover events.
#[derive(Debug, Clone, Default)]
pub struct RemoteGuiDragArbitrator {
    pub active_dragging_peer_id: Option<u64>,
}

impl RemoteGuiDragArbitrator {
    /// Returns `true` if `peer_id` is permitted to dispatch the pointer event.
    pub const fn try_acquire_or_move(&mut self, peer_id: u64, is_button_down: bool) -> bool {
        match self.active_dragging_peer_id {
            None => {
                if is_button_down {
                    self.active_dragging_peer_id = Some(peer_id);
                }
                true
            }
            Some(owner) if owner == peer_id => {
                if !is_button_down {
                    self.active_dragging_peer_id = None;
                }
                true
            }
            Some(_) => false,
        }
    }
}
