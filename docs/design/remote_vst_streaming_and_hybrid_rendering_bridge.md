# Remote VST3/CLAP Audio Streaming, Automatic `.vstem` Freezing & Pure-Rust `stdlib` Fallback Bridge

**Status:** Canonical Specification (`Track Group AF` in [`TODO_COLLAB_DAW_legacy.md`](../archive/TODO_COLLAB_DAW_legacy.md))
**Target Crates & Packages:** `crates/tonband/src/remote_vst/`, `crates/tonband/src/modules/vst3.rs`, `crates/tonband/src/modules/clap_host.rs`, `crates/tonalang/src/remote_vst/fallback.rs`
**Related Docs:** [`remote_vst_gui_rendering_and_pixel_streaming.md`](./remote_vst_gui_rendering_and_pixel_streaming.md), [`dsp_modules_plugin_hosting_and_audio_engine.md`](./dsp_modules_plugin_hosting_and_audio_engine.md), [`sota_ableton_collab_daw_master_design.md`](./sota_ableton_collab_daw_master_design.md)

---

## 1. The Heterogeneous Multi-User Plugin Dilemma

In collaborative music production, peers connect from fundamentally different hardware and operating system environments:

- **Studio Host Workstations (macOS / Windows / Linux Desktop)**: Host out-of-process commercial VST3 and CLAP binaries (`SandboxedVst3Node` in `crates/tonband/src/modules/vst3.rs` and `ClapNode` in `crates/tonband/src/modules/clap_host.rs` communicating with `tonband-plugin-host` / `tonband-clap-host` over lock-free POSIX shared-memory ringbuffers).
- **Thin, Mobile & Browser Peers (Phones, iPads/Tablets, WebAssembly Browsers, or Collaborators Missing a Commercial License)**: Cannot execute the host machine's native `.vst3` or `.clap` binary locally.

Tona eliminates silent tracks, missing-plugin errors, and manual stem bouncing via a **3-Tier Hybrid Remote Plugin Bridge** that transitions seamlessly between **Tier 1 (Live Sub-Mix Audio Streaming during active tweaking)**, **Tier 2 (Automatic Idle `.vstem` 24-Bit FLAC Freeze Caching during steady-state playback)**, and **Tier 3 (Pure-Rust `stdlib` Semantic Fallback when no host is online)**.

```
+--------------------------------------------------------------------------------------------------------------------+
|                              3-TIER HYBRID VST3 / CLAP COLLABORATIVE AUDIO BRIDGE                                  |
+--------------------------------------------------------------------------------------------------------------------+
|                                                                                                                    |
|  TIER 1: ACTIVE TWEAKING — LOW-LATENCY SUB-MIX STREAM (< 15 ms Glass-to-Glass)                                     |
|  [ Host Authority (`SandboxedVst3Node` / `ClapNode`) ]      [ Remote Peer (Phone / Tablet / Browser / Linux) ]     |
|  1. Receives remote MIDI + `RemoteParamEvent` via SHM  <=== Peer scrubs reflected knob or plays MIDI notes         |
|  2. Renders 48 kHz block -> taps post-node stereo bus                                                              |
|  3. Encodes 2.5ms Opus (256 kbps) or LAN Float32 PCM   ===> Jitter-buffered `RemoteStemReceiverNode` aligned       |
|                                                             to shared Ableton Link / WAN `AudioPllController`      |
|                                                                                                                    |
|  TIER 2: STEADY STATE (> 500 ms Idle) — AUTOMATIC BACKGROUND `.vstem` FREEZE (0 CPU / 0 Live Bandwidth)            |
|  Host detects 500 ms without MIDI/param mutations      ===> Background worker renders 24-bit FLAC `.vstem`         |
|  on the VST track                                           (`<ast_and_param_sha256>.vstem`), syncs to peers, and  |
|                                                             crossfades (2 ms equal-power) into local `AudioClip`   |
|                                                                                                                    |
|  TIER 3: OFFLINE / HOST DISCONNECTED — PURE-RUST `stdlib` COMPOSITE FALLBACK                                       |
|  Host offline & uncached MIDI phrase edited?           ===> Maps reflected plugin schema + params onto calibrated  |
|                                                             `crates/tonalang/stdlib/instruments/*.tona` patch     |
+--------------------------------------------------------------------------------------------------------------------+
```

---

## 2. Tier 1: Real-Time Low-Latency Opus / Float32 Sub-Mix Streamer (`crates/tonband/src/remote_vst/streamer.rs`)

### 2.1 Lock-Free Post-Plugin Sub-Mix Extraction on the Host

When a track in `tracks/*.tona` declares an external plugin (`plugin diva = Clap("Diva.clap")` or `plugin serum = Vst3("Serum.vst3")`, `Track L.4`):

1. **Authority Election**: The session server (`CollabSessionManager`) elects the connected peer that has the matching plugin binary (verified by plugin bundle ID + version) and lowest RTT as the `RemotePluginAuthority` for that node.
2. **Zero-Allocation RT Tap**:
   - Inside `SandboxedVst3Node::process` / `ClapNode::process`, after the child daemon returns the rendered stereo audio block (and auxiliary outputs `aux_out_1..4`, `Track M.2`) over the POSIX SHM ringbuffer, the audio thread pushes a fixed-size `RemoteStemBlock` (`256` stereo frames + exact `sample_pos` and `beat_pos`) into a pre-allocated `rtrb::Producer<RemoteStemBlock>`.
   - **0 heap allocations and 0 network syscalls** occur on the real-time audio thread.
3. **Non-RT Encoding & Transport**:
   - The dedicated network worker drains `rtrb::Consumer<RemoteStemBlock>` and encodes either:
     - **LAN Mode (`RTT < 3 ms`)**: Uncompressed 32-bit float stereo PCM frames (`2,048 B` per 256-sample block).
     - **WAN Mode**: Ultra-low-delay **Opus** (`48 kHz`, `256 kbps` CBR stereo, `2.5 ms` / `120-sample` frame size, lookahead `2.5 ms`, FEC enabled).

### 2.2 Bi-Directional Remote Parameter & Sample-Accurate MIDI Proxying

Leveraging **Track L.3** (MIDI input ports on `SandboxedVst3Node` / `ClapNode`), **Track M.3** (named parameter reflection), and **Track M.4** (sub-block sample-accurate SHM parameter automation):

- When a remote collaborator turns a knob (`serum.cutoff = 1420.hz`) or plays a MIDI controller on the VST track, the client sends a binary `RemotePluginControlPacket`:
  ```rust
  #[repr(C)]
  #[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
  pub struct RemotePluginControlPacket {
      pub node_id_hash: u64,
      pub target_beat: f64,
      pub param_id: u32,
      pub normalized_value: f32,
      pub sample_offset_in_block: u16,
      pub midi_status: u8,
      pub midi_data1: u8,
      pub midi_data2: u8,
      pub _pad: [u8; 3],
  }
  ```
- The host injects the event directly into the plugin's `IParameterValueQueue` (VST3) or `clap_event_param_value_t` (CLAP) at `sample_offset_in_block`, renders the audio, and streams the resulting stem back to all peers.

---

## 3. Tier 2: Automatic Background `.vstem` Freeze & 2 ms Crossfade (`crates/tonband/src/remote_vst/freeze.rs`)

Streaming live audio continuously for 10 static VST tracks would waste bandwidth and host CPU. In reality, a producer tweaks a synth for a few seconds and then moves on to another track:

```mermaid
stateDiagram-v2
    [*] --> Tier1_LiveStream: User touches VST knob or plays live MIDI
    Tier1_LiveStream --> IdleTimer: Last parameter/MIDI mutation
    IdleTimer --> Tier1_LiveStream: New mutation within < 500 ms
    IdleTimer --> BakingVstem: > 500 ms inactivity detected
    BakingVstem --> Tier2_FrozenVstem: 24-bit FLAC `.vstem` synced & 2ms equal-power crossfade
    Tier2_FrozenVstem --> Tier1_LiveStream: Instant unfreeze on any knob touch or note edit (< 1 block)
```

1. **Content-Addressed Freeze Key (`vstem_sha256`)**:
   - Computed as `BLAKE3 / SHA-256(plugin_bundle_id || plugin_state_chunk || track_midi_events_ast || track_automation_curves || bpm || sample_rate)`.
   - If `<storage_dir>/vstems/<vstem_sha256>.vstem` already exists in the session cache, freeze transition is instantaneous (`0 ms` render wait).
2. **Background Offline Bounce (`> 500 ms` Idle)**:
   - After `500 ms` without parameter or MIDI changes on that track, the host spawns an out-of-process/background render pass of the active loop/arrangement range into a `.vstem` container (24-bit lossless FLAC payload + JSON header containing transient onset frames for elastic warping if global BPM later changes!).
3. **Click-Free Tier 1 $\leftrightarrow$ Tier 2 Handover**:
   - Once the `.vstem` is replicated to a remote peer's disk/OPFS cache, the peer's `AudioRuntime` loads it into an `AudioClipNode` and crossfades from `RemoteStemReceiverNode` (Tier 1) to `AudioClipNode` (Tier 2) over a `2.0 ms` equal-power `WireCrossfadeRamp` ($w_1^2 + w_2^2 = 1.0$).
   - The instant any collaborator touches a knob on that VST (`WsClientMessage::TouchStart`), `AudioRuntime` crossfades back to Tier 1 live streaming on the very next audio block!

---

## 4. Tier 3: Pure-Rust `stdlib` Semantic Fallback (`crates/tonalang/src/remote_vst/fallback.rs`)

When the Studio Host disconnects (or a mobile producer is working offline on an airplane) and edits the MIDI melody of a VST track (invalidating the frozen `.vstem` cache), Tona never drops silent:

| Hosted Plugin Archetype                                                 | Reflected Parameter Clues (`Track M.3`)      | Calibrated Pure-Rust `stdlib` Fallback Patch                                                           |
| :---------------------------------------------------------------------- | :------------------------------------------- | :----------------------------------------------------------------------------------------------------- |
| **Wavetable / Supersaw Lead** (`Serum`, `Vital`, `Sylenth1`)            | `unison`, `wt_pos`, `cutoff`, `sub_level`    | `stdlib/instruments/supersaw_lead.tona` (`WavetableNode` + `ZdfLadderKernel`)                          |
| **Analog Subtractive / Bass** (`Diva`, `Monark`, `Repro`)               | `ladder`, `res`, `drive`, `env_mod`, `glide` | `stdlib/instruments/moog_bass.tona` or `reese_sub.tona` (`SynthNode` + `#ladder24`)                    |
| **Acid 303 Bassline** (`ABL3`, `Phoscyon`)                              | `accent`, `slide`, `diode`, `tuning`         | `stdlib/instruments/acid_303.tona` (`SynthNode` + `ZdfFilterType::DiodeLadder`)                        |
| **FM / Bell / EPiano** (`FM8`, `Operator`, `DX7`, `Lounge Lizard`)      | `op1..op4`, `ratio`, `fm_index`, `tine`      | `stdlib/instruments/rhodes_mk1.tona` or `fm_bell.tona` (`FmSynthNode`)                                 |
| **Acoustic / Physical Model** (`Kontakt`, `Pianoteq`, `Chromaphone`)    | `damp`, `stiffness`, `bow`, `exciter`        | `stdlib/instruments/felted_piano.tona` or `strings_ensemble.tona` (`WaveguideNode` / `ModalSynthNode`) |
| **Parametric / Dynamic EQ** (`Pro-Q 3`, `TDR Nova`)                     | `band1_freq`, `band1_gain`, `band1_q`        | `LinearPhaseEqNode` / `DynamicEqNode`                                                                  |
| **Vintage Compressor / Limiter** (`Pro-C 2`, `CLA-76`, `LA-2A`)         | `threshold`, `ratio`, `attack`, `release`    | `CompressorNode` (`sc_hpf_hz`, program-dependent `auto_release`)                                       |
| **Lush Plate / Shimmer Reverb** (`ValhallaVintageVerb`, `Supermassive`) | `decay`, `predelay`, `damping`, `shimmer`    | `FdnReverb` (4 Schroeder allpass diffusers + modulated 8-line tank)                                    |

- **Reflected Parameter Transfer**: All matching normalized/plain parameters (`cutoff`, `resonance`, `attack`, `decay`, `sustain`, `release`, `drive`, `mix`) captured in the last reflected `Vst3ParameterSchema` snapshot are automatically applied to the fallback `stdlib` node, and the UI displays an amber pill: `[⚡ Offline Synth Fallback (Diva -> Moog Ladder) · Reconnect Host or Bake .vstem]`.

---

## 5. Verification & Quality Gates

1. `test_tier1_remote_vst_stem_stream_and_sample_accurate_param_proxy`: Host runs `SandboxedVst3Node` (`dummy_vst3`); remote peer sends `NoteOn(60)` and a `RemotePluginControlPacket` sweeping `gain` from `1.0` to `0.25` at sample offset `64`; assert remote peer's `RemoteStemReceiverNode` outputs the matching attenuated sine wave within `< 15 ms` with zero audio-thread heap allocations.
2. `test_tier2_idle_500ms_auto_vstem_freeze_and_instant_touch_unfreeze`: Let a VST track play steady-state for `550 ms`; assert `.vstem` 24-bit FLAC is written, content hash matches, remote peer transitions to local `AudioClipNode` with `< -75 dBFS` crossfade error, and touching a VST knob restores Tier 1 live streaming within 1 block.
3. `test_tier3_stdlib_semantic_fallback_preserves_cutoff_and_adsr`: Disconnect host authority and edit MIDI notes on a `Vst3("Diva.vst3")` track with reflected `cutoff: 680.hz, resonance: 0.7, attack: 15.ms`; assert `fallback.rs` instantiates the pure-Rust `ZdfLadderKernel` synth with `cutoff == 680.0` and renders non-silent, in-key audio.
