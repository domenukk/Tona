# OS & Platform Integrations: Mobile `.tona` Streaming, Dynamic Audio Route Switching, 3D Spatial Audio, Web Workers & Desktop Multi-Out Sound Cards

**Status:** Canonical Specification (`Track Group AN` in [`TODO_COLLAB_DAW_legacy.md`](../archive/TODO_COLLAB_DAW_legacy.md))
**Target Crates & Packages:** `crates/tonband/src/engine/rt_os.rs`, `crates/tonband/src/dsp/spatial_acoustics/mod.rs`, `crates/tonarack/src/audio/backend.rs`, `crates/tonalang/src/workspace/export_and_bundle.rs`, `tona/`
**Related Docs:** [`synced_visualizations_multichannel_outs_and_punchin_fx.md`](./synced_visualizations_multichannel_outs_and_punchin_fx.md), [`session_management_and_import_export.md`](./session_management_and_import_export.md), [`adaptive_multi_form_factor_ui_and_live_play_sync.md`](./adaptive_multi_form_factor_ui_and_live_play_sync.md)

---

## 1. Executive Overview: Native-Grade OS Integration Across Every Form Factor

A state-of-the-art DAW that spans **Mobile Phones (iOS / Android)**, **Tablets (iPadOS / Android)**, **Web Browsers (WebAssembly / WebAudio / WebGPU / WebGL2)**, and **Desktop Workstations (Linux / macOS / Windows)** cannot treat the operating system as an afterthought. Each platform imposes distinct hardware, file-system, threading, and audio-routing invariants:

```
+--------------------------------------------------------------------------------------------------------------------+
|                              TONA CROSS-PLATFORM OS & HARDWARE INTEGRATION MATRIX                                |
+-----------------------------------+----------------------------------------+---------------------------------------+
| 1. MOBILE (iOS / iPadOS / Android)| 2. WEB BROWSER (`wasm32` / Workers)    | 3. DESKTOP (Linux / macOS / Windows)  |
| - Zero-extraction indexed `.tona` | - COOP/COEP `SharedArrayBuffer` +      | - ASIO, WASAPI Exclusive, CoreAudio   |
|   random-access `mmap`/`pread`    |   `wasm-bindgen-rayon` (`2..8` workers)|   HAL Aggregate, PipeWire, JACK, ALSA |
| - Native `.tona` UTI & Android    |   with 3s timeout single-thread FB     | - Live sound card hot-swap, sample    |
|   SAF `content://` FD streaming   | - Zero `Atomics.wait` on UI thread     |   rate (`44.1..192kHz`) & buffer size |
| - Ear-safe unplug auto-pause &    | - `unlockAudio()` gesture resume +     |   (`32..2048`) reconfiguration        |
|   Bluetooth/USB-C hot-swap + PLL  |   `AudioContext.setSinkId` output pick | - 32-In / 32-Out routing matrix:      |
| - Apple `CMHeadphoneMotionManager`| - WebGL2 `8192` texture limit override,|   Master `1/2`, Cue `3/4`, Stems      |
|   & Android 13+ `Spatializer` IMU |   `inverse_scale_factor` HiDPI & OPFS  |   `5..20`, DC-Coupled CV & `7.1.4`    |
+-----------------------------------+----------------------------------------+---------------------------------------+
                                                        |
                                        +---------------+---------------+
                                        | 3D SPATIAL AUDIO & BINAURAL   |
                                        | - `SpatialPosition3D` & Orbit |
                                        | - Pure-Rust Binaural HRTF     |
                                        | - 1st/3rd-Order Ambisonics    |
                                        | - Head-Tracking IMU Rotation  |
                                        +-------------------------------+
```

---

## 2. Mobile & Cross-Platform Asset Loading: Indexed Random-Access `.tona` Container

### 2.1 Why Naive Archive Extraction Fails on Phones & Web

On mobile devices (iOS/Android) and browser tabs, a producer may open a `.tona` project containing `300 MB` of 24-bit multi-take vocal recordings and frozen `.vstem` stems via AirDrop, the iOS Files app, an Android `content://` URI, or a cloud link.

- Decompressing an entire monolithic compressed archive into RAM triggers the iOS Jetsam / Android LMK (Low Memory Killer).
- Extracting hundreds of megabytes to a temporary directory before playback starts adds seconds of startup delay and wastes flash storage wear.

### 2.2 Indexed Seekable `.tona` V2/V3 Container Architecture (`TonaBundleIndex`)

Tona structures the `.tona` container with an **uncompressed fixed-offset Table of Contents (`TOC`) header** followed by **independently addressable Zstd-compressed text chunks and seekable 24-bit FLAC/PCM sample regions**:

```
┌─────────────────────────────────────────────────────────────────────────────────────────────────┐
│                         SEEKABLE RANDOM-ACCESS `.tona` CONTAINER LAYOUT                         │
├────────────────────┬────────────────────┬─────────────────────────┬─────────────────────────────┤
│ 0x00..0x40 (64 B)  │ 0x40..TOC_END      │ ZSTD TEXT & JJ SECTION  │ ALIGNED 4KB SAMPLE BLOB CAS │
│ - Magic: "VIBE\0\3"│ Uncompressed TOC:  │ - `main.tona`             │ - `samples/<blake3>.flac`   │
│ - Flags & Version  │ - Entry Name/Hash  │ - `tracks/*.tona`         │ - `vstems/<blake3>.vstem`   │
│ - TOC Byte Offset  │ - Byte Offset (u64)│ - `project.json`        │ - Precomputed 4-level       │
│ - TOC Byte Length  │ - Byte Length (u64)│ - `comments/threads`    │   `MipmapWaveformPyramid`   │
│ - 32B BLAKE3 Root  │ - Compression Kind │ - `.jj/` Revision Store │   stored inline for <1ms UI │
└────────────────────┴────────────────────┴─────────────────────────┴─────────────────────────────┘
```

1. **Instant `< 5 ms` Project Open (Zero Full-File Unpack)**:
   - On open, Tona reads only the 64-byte header, the `TOC`, the small Zstd-compressed `.tona` scripts / `.jj` metadata (`< 64 KB`), and the precomputed `MipmapWaveformPyramid` buckets (`Level 2/3` overview peaks).
   - The timeline waveforms, mixer, and code drawer render on screen in **`< 5 ms`** before a single full audio sample file is decoded!
2. **Zero-Copy `mmap` / `pread` & Scoped OS File Descriptors**:
   - **iOS / macOS**: Registers `UTExportedTypeDeclarations` (`com.tona.project`, `.tona`, `LSTypeIsPackage = false`, `LSSupportsOpeningDocumentsInPlace = true`). Opens external Files/iCloud documents inside `startAccessingSecurityScopedResource()` and memory-maps (`mmap`) or `pread`s 64 KB sample blocks on demand inside `SamplerNode`'s `disk_streaming.rs` worker.
   - **Android**: Registers `intent-filter` for `application/vnd.tona.project` and `.tona` extensions. Resolves Storage Access Framework `content://` URIs via `ContentResolver.openFileDescriptor(uri, "r")`, passing the raw Unix file descriptor (`fd`) across `dart:ffi` to Rust (`File::from_raw_fd(fd)`).
   - **Web Browser**: Mounts downloaded or drag-and-dropped `.tona` files into the browser's **Origin Private File System (OPFS)** and reads byte ranges synchronously inside a Web Worker via `FileSystemSyncAccessHandle.read(buffer, { at: offset })`—or streams byte ranges directly from `tona-server` via HTTP `Range: bytes=<start>-<end>`!

---

## 3. Dynamic Audio Output Switching & Ear-Safety State Machine

### 3.1 The Producer Route-Change Problem

On phones, laptops, and browsers, audio routes change constantly during a session:

- A producer unplugs 3.5mm/USB-C headphones or puts AirPods back in their case.
- A producer plugs in a multi-channel USB-C audio interface (e.g., 8-in/8-out class-compliant interface).
- Bluetooth headphones switch between high-quality A2DP playback profile (`48 kHz` stereo, ~120 ms latency) and HFP headset profile (`16 kHz` mono) if a naive app requests the built-in Bluetooth mic.

### 3.2 Canonical Route-Change State Machine (`AudioRouteManager`)

```mermaid
stateDiagram-v2
    [*] --> ActiveStream: Stream running on Device A (sampleRate_A, channels_A, latency_A)
    ActiveStream --> UnplugSafetyPause: OS Event `OldDeviceUnavailable` (Headphones Unplugged / BT Lost)
    UnplugSafetyPause --> PausedOnSpeaker: 64-sample cos² de-click & auto-pause transport (0 speaker blast!)
    ActiveStream --> HotSwapTransition: OS Event `NewDeviceAvailable` or User selects Device B in Preferences
    HotSwapTransition --> ReconfigureGraph: Transfer `AudioThreadState`, update `sample_rate` & `hardware_channels`
    ReconfigureGraph --> RecalibratePLL: Update `AudioPllController` output latency offset (`output_latency_ms`)
    RecalibratePLL --> ActiveStream: Resume playback with 64-sample sin² fade-in (< 15 ms handover)
```

1. **Mandatory Ear-Safety & Public-Speaker Guard (`OldDeviceUnavailable`)**:
   - On iOS (`AVAudioSessionRouteChangeReason.oldDeviceUnavailable`), Android (`AudioManager.ACTION_AUDIO_BECOMING_NOISY`), macOS/Windows/Linux device disconnect, and Web (`mediaDevices.ondevicechange` when active `sinkId` disappears):
   - The engine **immediately pauses transport playback** (with a 64-sample cosine fade-out) rather than silently continuing at full volume through the phone/laptop built-in speakers, and surfaces a non-intrusive toast: `[🎧 Headphones Disconnected — Playback Paused · Tap Space/Play to Continue on Speaker]`.
2. **Bluetooth A2DP Quality Preservation Rule (Mobile & Desktop)**:
   - When output is routed to Bluetooth headphones (AirPods, Sony WH-1000XM5), activating the Bluetooth microphone forces the Bluetooth stack from 48 kHz stereo A2DP down to 16 kHz mono HFP/SCO, ruining DAW audio fidelity.
   - Tona automatically defaults the **Audio Input Device** to the **Built-In Phone/Laptop Microphone** (or external USB mic) whenever a Bluetooth output route is active (`AVAudioSessionCategoryOption.allowBluetoothA2DP` without `allowBluetooth` HFP unless explicitly overridden in Preferences).
3. **Click-Free Runtime Device, Sample-Rate & Buffer-Size Switching (`crates/tonarack/src/audio/backend.rs`)**:
   - Upgrades `AudioContextWrapper` (`crates/tonarack/src/audio/backend.rs:533-732`) from startup-only `select_output_device()` to support `AudioBackendCommand::SwitchAudioDevice { host_id, output_device_id, input_device_id, sample_rate, buffer_frames }`:
     1. Applies a 64-sample $\cos^2$ fade-out on the outgoing `cpal::Stream`.
     2. Extracts the live `AudioThreadState` via an atomic handoff slot (`Arc<Mutex<Option<AudioThreadState>>>` touched only during device transitions, never on steady-state RT ticks).
     3. Calls `state.set_sample_rate(new_sample_rate)` and `state.hardware_channels = new_channels`, updating filter/delay/reverb sample rates in place while preserving 100% of spawned nodes, parameters, and playhead beat position.
     4. Spawns the new `cpal::Stream` (or `AudioContext.setSinkId(deviceId)` on Web), promotes the new audio thread via `promote_current_audio_thread(&RtThreadConfig::for_audio_buffer(sr, frames))` (`rt_os.rs`), and fades in over 64 samples!

---

## 4. 3D Spatial Audio, Binaural HRTF, Ambisonics & Head-Tracking (`spatial_acoustics.rs`)

Tona already includes `SpatialPosition3D` and `OrbitAcousticsProcessor` (`crates/tonband/src/dsp/spatial_acoustics/mod.rs`) modeling 3D spherical coordinates $(\theta_{\text{az}}, \phi_{\text{el}}, r)$, distance air-absorption lowpass filtering, near-field proximity bass boost, and rotational Doppler pitch shift.

We extend this into a complete **Multi-Target Spatial Audio Pipeline (`SpatialBinauralAndBedNode`)**:

### 4.1 Unified 3D Object & Ambisonic Intermediate Bus

Every track in the mixer can operate in standard Stereo Pan (`pan: -1.0..1.0`) or **3D Spatial Object Mode (`pos: [x, y, z]`)**:

1. **First-Order / Third-Order Ambisonics (FOA / HOA ACN-SN3D)**:
   - Encodes a mono/stereo track at spherical azimuth $\theta$ and elevation $\phi$ into 4-channel FOA ($W, Y, Z, X$):
     $$W = s, \quad Y = s \cdot \sin\theta \cos\phi, \quad Z = s \cdot \sin\phi, \quad X = s \cdot \cos\theta \cos\phi$$
2. **Head-Tracking IMU Quaternion Rotation ($q\_{\text{head}}^{-1}$)**:
   - On iOS/macOS (`CMHeadphoneMotionManager` for AirPods Pro/Max/Beats), Android 13+ (`Spatializer.OnHeadTrackerAvailableListener`), and Web (`AbsoluteOrientationSensor` / WebXR):
   - Reads the listener's head orientation quaternion $q_{\text{head}}$ at 60–120 Hz, writes it into a lock-free `AtomicU64` packed quaternion, and rotates the FOA $(Y, Z, X)$ vector by $R(q_{\text{head}}^{-1})$ before binaural decoding so the virtual studio monitors stay fixed in the room when the producer turns their head!
3. **Pure-Rust Zero-Allocation Binaural HRTF Decoder (Headphones)**:
   - Combines Woodworth fractional-delay Interaural Time Difference ($\text{ITD}(\theta) = \frac{a}{c}(\theta + \sin\theta)$, interpolated via 4-point Hermite / allpass), frequency-dependent Interaural Level Difference (spherical head-shadow SVF shelf at $f_c = 1.8\text{ kHz}$), pinna elevation notch biquad ($6\text{--}11\text{ kHz}$), and `OrbitAcousticsProcessor` distance air-absorption LPF + early room reflections.
4. **Discrete Multi-Speaker Bed Decoder (`5.1`, `7.1`, `7.1.4`)**:
   - When `OutputBusTarget` is set to `SurroundBed5_1`, `SurroundBed7_1`, or `AtmosBed7_1_4` on a multi-channel desktop audio interface, decodes the 3D object coordinates via Vector Base Amplitude Panning (VBAP) across the physical speaker array plus a dedicated 120 Hz Linkwitz-Riley LFE sub-bass feed.

---

## 5. Web Browser (`wasm32`) Deep Integration: Lessons from `tona`

Building directly on the production fixes proven in [`crates/tonarack/src/lib.rs`](../../crates/tonarack/src/lib.rs), [`modular_synth.html`](../../modular_synth.html), [`scripts/serve_wasm.py`](../../scripts/serve_wasm.py), and [`tona/web/tonband.js`](../../tona/web/tonband.js):

| Browser Challenge                                                          | Proven `tona` Root Cause                                                                                                                                              | Canonical SOTA Architecture in Tona                                                                                                                                                                                                                                                                                   |
| :------------------------------------------------------------------------- | :-------------------------------------------------------------------------------------------------------------------------------------------------------------------- | :-------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **`std::thread::spawn` Panics with `Unsupported` on `wasm32`**             | `cpal` without `wasm-bindgen` feature returns `Null` host, triggering native `HeadlessAudioPump` thread spawn.                                                        | Enable `cpal/wasm-bindgen`, gate native thread pump behind `#[cfg(not(target_arch = "wasm32"))]`, and drive DSP via WebAudio `AudioWorklet` / lookahead Web Worker (`tonband.js`).                                                                                                                                    |
| **`wasm-bindgen-rayon` Hang When COOP/COEP Is Absent or Blocked**          | `SharedArrayBuffer` requires `window.crossOriginIsolated === true`; calling `start_worker_pool` without it or on excessive thread counts deadlocks startup.           | Serve with `Cross-Origin-Opener-Policy: same-origin` + `Cross-Origin-Embedder-Policy: require-corp` (`serve_wasm.py`), cap threads to `min(max(2, hw - 2), 8)`, and wrap `start_worker_pool` in a `3000 ms` `Promise.race` timeout that gracefully falls back to single-threaded mode (`modular_synth.html:144-166`). |
| **`Atomics.wait` Throws `TypeError` on Browser Main Thread**               | Browsers forbid blocking `Atomics.wait` on the main UI thread.                                                                                                        | Never block on mutexes/condvars on the UI thread; all `AudioBackend` $\leftrightarrow$ UI communication uses lock-free `crossbeam_queue::ArrayQueue` / `rtrb` (`try_receive` / `pop`).                                                                                                                                |
| **WebGL2 `TextureView is invalid` on 4K / Retina Viewports (`> 2048 px`)** | `wgpu::Limits::downlevel_webgl2_defaults()` caps `max_texture_dimension_1d/2d` at `2048`.                                                                             | Explicitly override `max_texture_dimension_1d: 8192` and `max_texture_dimension_2d: 8192` on `downlevel_webgl2_defaults()` (`crates/tonarack/src/lib.rs:237-243`).                                                                                                                                                    |
| **HiDPI 2x Retina Viewport Scissor Overflow & 3D Cable Misalignment**      | Bevy 0.19 `ComputedNode::size()` is already in physical pixels; multiplying by `window.scale_factor()` a second time doubles the scissor rect past the render target. | Use `computed.size()` directly for physical camera viewports (clamped to `physical_width/height`) and multiply by `computed.inverse_scale_factor` for logical layout (`editor.rs`, `physics.rs`).                                                                                                                     |
| **Browser Autoplay Policy Suspends `AudioContext` on Load**                | Browsers start `AudioContext` in `'suspended'` state until a trusted user gesture occurs.                                                                             | Intercept `window.AudioContext` constructor (`modular_synth.html:99-124`) and attach passive `click`, `pointerdown`, `keydown`, and `touchstart` listeners calling `ctx.resume()`.                                                                                                                                    |
| **Web MIDI Crash on Non-HTTPS / Plain LAN Origins**                        | `navigator.requestMIDIAccess` is `undefined` on insecure origins, causing an unhandled JS exception.                                                                  | Guard with `js_sys::Reflect::get(&navigator, &"requestMIDIAccess".into())` before invoking Web MIDI (`crates/tonarack/src/modules/midi_input.rs`).                                                                                                                                                                    |
| **130 MB Unstripped WASM Download & Proxy Keep-Alive Stalls**              | Debug/symbol sections bloat `.wasm` to 130 MB; HTTP/1.1 reverse proxies stall 30s on keep-alive.                                                                      | Strip with `llvm-strip --strip-all`, pre-compress with `gzip -6` (`130 MB -> 16.8 MB` `.wasm.gz`), serve with `Content-Encoding: gzip` and `Connection: close` (`serve_wasm.py`).                                                                                                                                     |

---

## 6. Verification & Quality Gates

1. `test_seekable_tona_bundle_toc_header_and_zero_extraction_slice_read`: Package a `.tona` bundle containing `main.tona`, 2 tracks, and a 1 MB sample blob; read only the 64-byte header + `TOC` (`< 2 KB` read) to resolve the sample's byte offset and read a 4,096-byte slice from the middle of the sample without extracting the archive.
2. `test_audio_route_manager_unplug_auto_pauses_with_64_sample_declick`: Simulate `RouteChangeEvent::OldDeviceUnavailable` during active playback; assert transport transitions to `Paused`, applies the 64-sample cosine ramp-down (`0` click transient), and emits the headphone-disconnect status banner.
3. `test_binaural_hrtf_and_head_tracking_quaternion_rotation`: Place a $440\text{ Hz}$ source straight ahead $(\theta = 0^\circ, \phi = 0^\circ)$ where $L \equiv R$ (`ITD = 0, ILD = 0 dB`); apply a $+45^\circ$ yaw head-tracking quaternion $q_{\text{head}}$ (head turns right $\implies$ source shifts to left ear); assert left-ear signal leads right-ear signal in phase ($\text{ITD} > 0.3\text{ ms}$) and left-ear high-frequency RMS ($> 2\text{ kHz}$) exceeds right-ear RMS by $\ge 3.5\text{ dB}$.
4. `test_runtime_audio_device_and_sample_rate_hotswap_preserves_graph_state`: Switch `AudioThreadState` from `44,100 Hz` (2 channels) to `48,000 Hz` (8 channels) mid-playback; assert active synth voices and reverb tails continue without resetting `current_beat` or dropping nodes.
