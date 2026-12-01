//! 64-Bit Tile Hashing, 256-Slot Content-Addressed Tile LRU Ring Cache & 2D Diamond Motion Search.

use alloc::vec::Vec;

/// Number of entries in the content-addressed tile ring cache (`u8` slot index `0..=255`).
pub const TILE_CACHE_SLOTS: usize = 256;

/// Maximum integer motion search displacement in pixels (`[-16, +16]^2`).
pub const MAX_MOTION_DISPLACEMENT: i8 = 16;

/// Computes a non-zero 64-bit FNV-1a hash of a contiguous RGBA8 tile slice.
#[inline]
#[must_use]
pub fn hash_tile_rgba(rgba_bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for &b in rgba_bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    if hash == 0 { 1 } else { hash }
}

/// Cached tile entry in the 256-slot content-addressed ring cache.
#[derive(Debug, Clone, Default)]
pub struct CachedTileEntry {
    pub content_hash: u64,
    pub width: u16,
    pub height: u16,
    pub rgba_bytes: Vec<u8>,
}

/// Synchronized 256-slot content-addressed tile ring cache shared by encoder and decoder.
///
/// When a popup menu closes, a tab toggles back, or a meter returns to a prior state,
/// the encoder emits a 1-byte `TileCodingMode::CacheHit { slot }` instead of re-encoding.
#[derive(Debug, Clone)]
pub struct TileLruCache {
    slots: Vec<CachedTileEntry>,
    next_slot: u8,
}

impl Default for TileLruCache {
    fn default() -> Self {
        Self::new()
    }
}

impl TileLruCache {
    #[must_use]
    pub fn new() -> Self {
        Self {
            slots: alloc::vec![CachedTileEntry::default(); TILE_CACHE_SLOTS],
            next_slot: 0,
        }
    }

    /// Searches for a byte-exact matching tile in the 256-slot cache.
    #[must_use]
    pub fn find_slot(
        &self,
        content_hash: u64,
        width: u16,
        height: u16,
        rgba_bytes: &[u8],
    ) -> Option<u8> {
        for (idx, entry) in self.slots.iter().enumerate() {
            if entry.content_hash == content_hash
                && entry.width == width
                && entry.height == height
                && entry.rgba_bytes == rgba_bytes
            {
                return Some(idx as u8);
            }
        }
        None
    }

    /// Inserts a newly coded/decoded tile into the deterministic ring slot.
    pub fn insert(
        &mut self,
        content_hash: u64,
        width: u16,
        height: u16,
        rgba_bytes: Vec<u8>,
    ) -> u8 {
        let slot = self.next_slot;
        self.slots[slot as usize] = CachedTileEntry {
            content_hash,
            width,
            height,
            rgba_bytes,
        };
        self.next_slot = self.next_slot.wrapping_add(1);
        slot
    }

    /// Retrieves the cached RGBA8 bytes for `slot`.
    #[must_use]
    pub fn get(&self, slot: u8) -> Option<&CachedTileEntry> {
        let entry = self.slots.get(slot as usize)?;
        if entry.content_hash == 0 || entry.rgba_bytes.is_empty() {
            None
        } else {
            Some(entry)
        }
    }
}

/// Borrowed RGBA8888 framebuffer slice paired with its pixel dimensions.
#[derive(Debug, Clone, Copy)]
pub struct FrameBufferView<'a> {
    /// Interleaved RGBA8888 pixel bytes (`width_px * height_px * 4`).
    pub rgba: &'a [u8],
    /// Framebuffer width in pixels.
    pub width_px: usize,
    /// Framebuffer height in pixels.
    pub height_px: usize,
}

/// Axis-aligned rectangular tile region within a framebuffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TileRect {
    /// Tile top-left X coordinate in pixels.
    pub x0: usize,
    /// Tile top-left Y coordinate in pixels.
    pub y0: usize,
    /// Tile width in pixels.
    pub width_px: usize,
    /// Tile height in pixels.
    pub height_px: usize,
}

/// Extracts a `tile.width_px x tile.height_px` reference patch from `ref_frame` shifted by
/// motion vector `(dx, dy)` (where content at `(x0 - dx, y0 - dy)` in `ref_frame` moved to `(x0, y0)`).
#[must_use]
pub fn extract_motion_patch(
    ref_frame: FrameBufferView<'_>,
    tile: TileRect,
    dx: i8,
    dy: i8,
) -> Vec<u8> {
    let mut patch = Vec::with_capacity(tile.width_px * tile.height_px * 4);
    let max_x = ref_frame.width_px.saturating_sub(1) as isize;
    let max_y = ref_frame.height_px.saturating_sub(1) as isize;

    for row in 0..tile.height_px {
        let sy = ((tile.y0 + row) as isize - isize::from(dy)).clamp(0, max_y) as usize;
        for col in 0..tile.width_px {
            let sx = ((tile.x0 + col) as isize - isize::from(dx)).clamp(0, max_x) as usize;
            let idx = (sy * ref_frame.width_px + sx) * 4;
            patch.extend_from_slice(&ref_frame.rgba[idx..idx + 4]);
        }
    }
    patch
}

/// Computes sub-sampled Sum of Absolute Differences (SAD) between `tile_rgba`
/// and `ref_frame` displaced by `(dx, dy)`.
#[inline]
fn compute_patch_sad(
    ref_frame: FrameBufferView<'_>,
    tile: TileRect,
    tile_rgba: &[u8],
    dx: i8,
    dy: i8,
    step: usize,
) -> u64 {
    let max_x = ref_frame.width_px.saturating_sub(1) as isize;
    let max_y = ref_frame.height_px.saturating_sub(1) as isize;
    let mut sad = 0u64;

    let mut row = 0;
    while row < tile.height_px {
        let sy = ((tile.y0 + row) as isize - isize::from(dy)).clamp(0, max_y) as usize;
        let mut col = 0;
        while col < tile.width_px {
            let sx = ((tile.x0 + col) as isize - isize::from(dx)).clamp(0, max_x) as usize;
            let ref_idx = (sy * ref_frame.width_px + sx) * 4;
            let tile_idx = (row * tile.width_px + col) * 4;
            sad += u64::from(tile_rgba[tile_idx].abs_diff(ref_frame.rgba[ref_idx]))
                + u64::from(tile_rgba[tile_idx + 1].abs_diff(ref_frame.rgba[ref_idx + 1]))
                + u64::from(tile_rgba[tile_idx + 2].abs_diff(ref_frame.rgba[ref_idx + 2]))
                + u64::from(tile_rgba[tile_idx + 3].abs_diff(ref_frame.rgba[ref_idx + 3]));
            col += step;
        }
        row += step;
    }
    sad
}

/// Searches `[-16, +16]^2` in `ref_frame` using a coarse-to-fine diamond/grid search to find
/// the best displacement vector `(dx, dy)` and its full-resolution SAD compared to `zero_sad`.
#[must_use]
pub fn find_best_motion_vector(
    ref_frame: FrameBufferView<'_>,
    tile: TileRect,
    tile_rgba: &[u8],
) -> (i8, i8, u64, u64) {
    let zero_sad = compute_patch_sad(ref_frame, tile, tile_rgba, 0, 0, 1);
    if zero_sad == 0 {
        return (0, 0, 0, 0);
    }

    // Coarse pass (step = 4) over even displacements in [-16, +16]^2
    let zero_coarse = compute_patch_sad(ref_frame, tile, tile_rgba, 0, 0, 4);
    let mut best_dx = 0i8;
    let mut best_dy = 0i8;
    let mut best_coarse = zero_coarse;

    let mut dy = -MAX_MOTION_DISPLACEMENT;
    while dy <= MAX_MOTION_DISPLACEMENT {
        let mut dx = -MAX_MOTION_DISPLACEMENT;
        while dx <= MAX_MOTION_DISPLACEMENT {
            if dx != 0 || dy != 0 {
                let c_sad = compute_patch_sad(ref_frame, tile, tile_rgba, dx, dy, 4);
                if c_sad < best_coarse {
                    best_coarse = c_sad;
                    best_dx = dx;
                    best_dy = dy;
                }
            }
            dx += 2;
        }
        dy += 2;
    }

    // Small diamond refinement (+/- 1 px around coarse winner) at full resolution (step = 1)
    let mut best_full_sad = zero_sad;
    let mut final_dx = 0i8;
    let mut final_dy = 0i8;

    for d_y in -2i8..=2 {
        for d_x in -2i8..=2 {
            let cand_x = (best_dx + d_x).clamp(-MAX_MOTION_DISPLACEMENT, MAX_MOTION_DISPLACEMENT);
            let cand_y = (best_dy + d_y).clamp(-MAX_MOTION_DISPLACEMENT, MAX_MOTION_DISPLACEMENT);
            if cand_x == 0 && cand_y == 0 {
                continue;
            }
            let full_sad = compute_patch_sad(ref_frame, tile, tile_rgba, cand_x, cand_y, 1);
            if full_sad < best_full_sad {
                best_full_sad = full_sad;
                final_dx = cand_x;
                final_dy = cand_y;
            }
        }
    }

    (final_dx, final_dy, best_full_sad, zero_sad)
}
