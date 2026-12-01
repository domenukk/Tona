# SOTA `no_std` Screen-Content Video & Differential GUI Streaming Codec (`gui_codec/`) + Reflected Vector Knob Rack

**Status:** Canonical Specification (`Track Group AF.3` in [`TODO_COLLAB_DAW_legacy.md`](../archive/TODO_COLLAB_DAW_legacy.md))
**Target Crates & Packages:** `crates/tonband/src/remote_vst/gui_codec/`, `crates/tonband-plugin-host`, `crates/tonband-clap-host`, `tona/`
**Related Docs:** [`remote_vst_streaming_and_hybrid_rendering_bridge.md`](./remote_vst_streaming_and_hybrid_rendering_bridge.md), [`modular_docking_window_system_and_layout_engine.md`](./modular_docking_window_system_and_layout_engine.md)

---

## 1. Executive Summary & Why Standard Video Codecs Fail on DAW Plugin GUIs

When a collaborator on a Linux workstation, iPad/Android tablet, mobile phone, or WebAssembly browser interacts with a hosted commercial VST3 or CLAP plugin (`Vst3("Serum.vst3")`, `Clap("Diva.clap")`, `Vst3("Pro-Q 3.vst3")`) running on a studio host machine, standard video and remote-desktop codecs fail for two opposite reasons:

1. **Generic Camera Video Codecs (H.264 / VP8 4:2:0)**:
   - Chroma subsampling (`YUV 4:2:0`) blurs 1-pixel anti-aliased parameter labels (`"1420.0 Hz"`, `"-18.4 dB"`) and washes out thin 1px neon cyan/magenta EQ and oscilloscope curves against dark slate backgrounds.
   - Heavy DCT/quantization ringing creates mosquito noise around sharp hardware vector dials, and multi-frame B/P-frame lookahead adds latency.
2. **Naive Independent Dirty-Tile PNG / LZ4 Snapshots**:
   - Re-encoding an entire $64 \times 64$ tile from scratch whenever a rotary knob needle rotates by $1^\circ$, a level meter ticks by 2 pixels, or a preset browser scrolls by 4 pixels wastes $10\times\text{–}25\times$ bandwidth because it ignores **inter-frame temporal correlation**, **2D translational scrolling motion**, **repeating UI states (A $\to$ B $\to$ A)**, and **screen-content palette sparsity**.

Tona solves this with a **Dual-Mode Remote Plugin UI** backed by a bespoke, **100% `no_std` + WASM-native Screen-Content Video & Differential GUI Streaming Codec (`crates/tonband/src/remote_vst/gui_codec/`)**:

- **Mode A — Schema-Reflected Hardware Vector Rack (`0 KB/s` Video Bandwidth)**:
  Uses Track M.3 `ReflectedParamDescriptor` introspection to render native 120 FPS Flutter `TactileRotaryKnob` cards with Bitwig modulation rings and `.tona` AST span sync.
- **Mode B — SOTA Hybrid Screen-Content Video & Differential GUI Stream (`gui_codec/`)**:
  Combines **Reversible `YCoCg-R` Color Transform**, **64-bit SIMD Tile Hashing (`Skip`)**, **256-Slot Content-Addressed LRU Tile Cache (`CacheHit` in 1 byte)**, **2D Diamond-Search Motion Estimation (`MotionCompensated` for scrolling lists/EQ nodes)**, **AV1-SCC Style Palette Indexing (`Palette` for flat UI/text)**, **Temporal Residual + QOI 64-Entry Running Hash Cache (`TemporalDelta` for rotating knobs/meters)**, and **LOCO-I / JPEG-LS Median Edge Detector (`IntraKeyframe`)**—all in pure `no_std` Rust that compiles directly to `wasm32-unknown-unknown` for 120 FPS in-browser decoding!

---

## 2. Modular `no_std` Folder & Separation-of-Concerns Architecture

All codec components live in a clean, self-contained `no_std` (+ `alloc`) module hierarchy under `crates/tonband/src/remote_vst/gui_codec/` with zero OS or C library dependencies:

```
crates/tonband/src/remote_vst/
├── mod.rs                      # Exports `streamer`, `freeze`, and `gui_codec`
├── streamer.rs                 # Tier 1 low-latency audio stem streamer & parameter proxy
├── freeze.rs                   # Tier 2 idle (>500ms) 24-bit `.vstem` freeze cache
└── gui_codec/                  # Tier 1/2 SOTA `no_std` Screen-Content GUI Video Codec
    ├── mod.rs                  # Public `GuiStreamEncoder`, `GuiStreamDecoder`, `GuiFramePacket`,
    │                           # `QualityProfile`, `GuiStreamStats`, coordinate & drag arbitration
    ├── color_space.rs          # Reversible integer `YCoCg-R` + Alpha transform & dead-zone quantizer
    ├── motion_and_cache.rs     # 64-bit FNV-1a/XXH3 tile hash, 256-slot LRU Content-Addressed Tile
    │                           # Cache (`CacheHit`), and 2D Diamond-Search Motion Estimator (`dx, dy`)
    ├── predictors.rs           # AV1-SCC Palette mode, Temporal YCoCg-R Residual + 64-slot QOI running
    │                           # color cache + zero-run RLE, and LOCO-I Median Edge Detector (MED)
    └── tests.rs                # Bit-exact roundtrip, motion vector, cache hit, & bandwidth benchmarks
```

---

## 3. The 6-Stage SOTA Screen-Content GUI Video Pipeline

```mermaid
flowchart TD
    InFrame["Incoming RGBA8 Frame ($W \times H$, 60-120 FPS)"] --> Grid["Partition into $64 \times 64$ Macro-Tiles"]
    Grid --> HashCheck{"Stage 1: 64-bit Tile Hash == Prev Tile $(tx, ty)$?"}
    HashCheck -->|"Yes (Static Background)"| ModeSkip["Emit `TileCodingMode::Skip` (0 Payload Bytes)"]
    HashCheck -->|"No (Tile Modified)"| CacheCheck{"Stage 2: Hash in 256-Slot LRU Tile Cache?"}
    CacheCheck -->|"Yes (Menu Closed / Meter Blinked / Tab Return)"| ModeCache["Emit `TileCodingMode::CacheHit(slot)` (1 Byte!)"]
    CacheCheck -->|"No"| ColorConv["Stage 3: Reversible Integer `RGBA8 -> YCoCg-R` Transform"]
    ColorConv --> PaletteCheck{"Stage 4: Unique Colors in Tile <= 16?"}
    PaletteCheck -->|"Yes (Flat Vector UI / Text)"| ModePalette["Emit `TileCodingMode::Palette` (Color Table + Packed Index Runs)"]
    PaletteCheck -->|"No (Gradients / Knobs / Scopes)"| MotionSearch["Stage 5: 2D Diamond Motion Search $\vec{v} = (\Delta x, \Delta y) \in [-16, +16]^2$"]
    MotionSearch -->|"Low Motion SAD"| ModeMotion["Emit `TileCodingMode::MotionCompensated { dx, dy }` + Sparse Residual"]
    MotionSearch -->|"In-Place Knob / Meter Change"| ModeTemporal["Emit `TileCodingMode::TemporalDelta` (Zero-Runs + 64-Slot QOI Cache + Small `YCoCg-R` Diffs)"]
    MotionSearch -->|"New Scene / Keyframe"| ModeIntra["Emit `TileCodingMode::IntraKeyframe` (LOCO-I Median Edge Detector + Residual)"]
```

### 3.1 Stage 1 & 2: Temporal Skip & 256-Slot Content-Addressed LRU Tile Cache (`motion_and_cache.rs`)

- **Zero-Byte Skip (`TileCodingMode::Skip`)**: Unchanged $64 \times 64$ tiles emit 0 delta packets.
- **1-Byte State Recall (`TileCodingMode::CacheHit { slot: u8 }`)**:
  - Both `GuiStreamEncoder` and `GuiStreamDecoder` maintain a deterministic 256-slot LRU ring cache mapping `u64` tile content hashes to decoded $64 \times 64$ RGBA8 blocks.
  - In DAW workflows, producers constantly open/close dropdown menus, hover/unhover tooltips, toggle bypass switches, and watch LEDs/meters cycle through repeating states. Whenever a tile returns to any of the last 256 unique states seen anywhere on screen, the encoder transmits a **1-byte `CacheHit(slot)`** (`16,384 : 1` compression ratio, `0` math on decode!).

### 3.2 Stage 3: Reversible Integer Color Transform (`YCoCg-R` in `color_space.rs`)

Standard RGB channels are highly correlated ($\rho_{RG} > 0.85$). Converting $(R, G, B, A) \in [0, 255]^4$ into Luma ($Y$), Orange Chroma ($\text{Co}$), and Green Chroma ($\text{Cg}$) via lifting steps uses **pure integer additions and bit-shifts with zero floating-point rounding loss**:
$$\text{Co} = R - B, \qquad t = B + (\text{Co} \gg 1), \qquad \text{Cg} = G - t, \qquad Y = t + (\text{Cg} \gg 1)$$
And the exact lossless inverse on the browser/WASM decoder:
$$t = Y - (\text{Cg} \gg 1), \qquad G = \text{Cg} + t, \qquad B = t - (\text{Co} \gg 1), \qquad R = B + \text{Co}$$

- In **`QualityProfile::Lossless`** (`quant_shift = 0`), reconstruction is **100% bit-exact** (PSNR = $\infty$).
- In **`QualityProfile::PerceptualNearLossless { quant_shift }`** (used automatically on cellular links when a full-screen 3D waterfall spectrogram updates every pixel at 60 FPS), $\text{Co}$ and $\text{Cg}$ residuals are right-shifted by `quant_shift` ($1\text{ or }2\text{ bits}$) while keeping text edges sharp at 4:4:4 resolution!

### 3.3 Stage 4: AV1-SCC Style Intra-Tile Palette Coding (`TileCodingMode::Palette` in `predictors.rs`)

Synthesizer panels, piano rolls, and preferences dialogs contain large regions of flat chassis colors and crisp anti-aliased text with $\le 16$ distinct colors per tile:

- When the unique color count $K \le 16$, the encoder emits the $K \times 4$-byte RGBA palette table followed by run-length-encoded palette indices, compressing flat UI tiles from `16,384` bytes down to **`40–180` bytes** (`> 90x` lossless compression).

### 3.4 Stage 5: 2D Diamond-Search Motion Compensation (`TileCodingMode::MotionCompensated` in `motion_and_cache.rs`)

When a user drags a floating EQ node in FabFilter Pro-Q 3, scrolls a preset list, or pans a wavetable editor, pixels translate across the screen by $(\Delta x, \Delta y)$:

- The encoder runs a fast **Small/Large Diamond Search** over $(\Delta x, \Delta y) \in [-16, +16]^2$ in the reference framebuffer (`prev_rgba`), evaluating Luma SAD (Sum of Absolute Differences) on a $4 \times 4$ subsampled grid:
  $$\text{SAD}(\Delta x, \Delta y) = \sum_{(u, v)} \big|Y_{\text{cur}}(x_0 + u, y_0 + v) - Y_{\text{prev}}(x_0 + u + \Delta x, y_0 + v + \Delta y)\big|$$
- If the best motion vector $(\Delta x^_, \Delta y^_)$ reduces SAD by $> 50\%$ vs. $(0, 0)$, the encoder emits `MotionCompensated { dx, dy }` and encodes only the sparse post-motion residual!

### 3.5 Stage 6: Temporal `YCoCg-R` Residual + QOI Cache & LOCO-I Spatial Keyframes (`predictors.rs`)

- **`TileCodingMode::TemporalDelta` (Rotating Knobs, Faders & Oscilloscopes)**:
  - Subtracts the reference patch (at $(0, 0)$ or $(\Delta x^_, \Delta y^_)$) in `YCoCg-R` space.
  - Because $85\%\text{–}98\%$ of pixels inside a $64 \times 64$ knob tile are untouched background chassis, unchanged pixel runs ($\Delta Y = \Delta \text{Co} = \Delta \text{Cg} = \Delta A = 0$) collapse into 1-byte/2-byte **Zero-Run opcodes** (`OP_ZERO_RUN`), while the moving needle/arc pixels are encoded via a 64-entry running color hash table (`index = (r*3 + g*5 + b*7 + a*11) & 63`), 1-byte small Luma/Chroma diffs (`dY in -4..3, dCo in -2..1, dCg in -2..1`), 2-byte medium diffs (`dY in -32..31, dCo/dCg in -8..7`), or full 4-byte literals.
- **`TileCodingMode::IntraKeyframe` (LOCO-I / JPEG-LS Median Edge Detector)**:
  - For initial keyframes or newly uncovered tiles, predicts each pixel from North ($N$), West ($W$), and North-West ($NW$) neighbors:
    $$\hat{p} = \begin{cases} \min(N, W) & \text{if } NW \ge \max(N, W) \\ \max(N, W) & \text{if } NW \le \min(N, W) \\ N + W - NW & \text{otherwise} \end{cases}$$
    encoding the prediction residual with the same zero-run + small-diff `YCoCg-R` entropy stream.

---

## 4. Browser WebAssembly (`wasm32`) & Flutter Integration

Because `crates/tonband/src/remote_vst/gui_codec/` is 100% `no_std` + `alloc` with zero platform-specific dependencies:

- **In Browser (`wasm32-unknown-unknown`)**: `GuiStreamDecoder::decode_frame(&mut self, packet: &GuiFramePacket) -> &[u8]` runs directly inside the WebAssembly module, updating a persistent `Uint8ClampedArray` / `ImageData` backing buffer in `< 0.4 ms` per 1080p frame for direct zero-copy upload to an HTML5 `<canvas>` / WebGL texture.
- **In Native Flutter (`dart:ffi`)**: `GuiStreamDecoder` writes directly into the `ui.decodeImageFromPixels` RGBA8 buffer.
- **Aspect-Ratio Letterbox Input Mapping & Multi-User Drag Arbitration**: `map_letterboxed_gui_coords` and `RemoteGuiDragArbitrator` ensure mouse, multitouch, and scroll wheel events map to exact native plugin coordinates while locking active drag gestures to the initiating peer.

---

## 5. Verification & Benchmark Gates (`gui_codec/tests.rs`)

1. `test_ycocgr_reversible_color_transform_bit_exact`: Verify `ycocgr_to_rgba(rgba_to_ycocgr(px))` is 100% bit-identical across all primary, secondary, greyscale, and random RGBA8 values.
2. `test_gui_codec_rotary_knob_sweep_temporal_delta_compression`: Render a $512 \times 512$ ($1\text{ MB}$ raw RGBA8) synthesizer UI and rotate a knob needle across 10 frames; assert `GuiStreamEncoder` encodes each delta frame into `< 4 KB` (`> 250x` compression ratio vs raw frame) with **100% bit-exact reconstruction** on `GuiStreamDecoder`.
3. `test_gui_codec_lru_cache_hit_on_menu_open_close_and_meter_blink`: Transition UI Frame $A \to B \to A$; assert Frame 3 ($B \to A$) emits `TileCodingMode::CacheHit` (`1` byte per modified tile) and reconstructs Frame $A$ with 0 pixel errors.
4. `test_gui_codec_2d_diamond_motion_compensation_on_scrolling_list`: Scroll a $64 \times 64$ preset list region by `(dx = +6, dy = -4)` pixels; assert the motion estimator recovers `(6, -4)` and reconstructs the frame bit-for-bit.
5. `test_gui_codec_av1_scc_palette_mode_on_flat_ui_tiles`: Encode a 6-color vector UI tile; assert `TileCodingMode::Palette` is selected and compresses the `16,384`-byte tile to `< 256` bytes.
