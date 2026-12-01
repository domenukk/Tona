// Re-exports the canonical AudioWorkletGlobalScope polyfills and 768-float
// binary telemetry offsets from `tonband/worklet` (`../pkg/worklet.mjs`).

export {
  BINARY_TELEMETRY_F32_LEN,
  PlanarRenderView,
  TELEM_IDX_BPM,
  TELEM_IDX_CURRENT_BEAT,
  TELEM_IDX_INTEGRATED_LUFS,
  TELEM_IDX_LOOP_LEN_BEATS,
  TELEM_IDX_LOOP_START_BEAT,
  TELEM_IDX_MOMENTARY_LUFS,
  TELEM_IDX_PEAK_L,
  TELEM_IDX_PEAK_R,
  TELEM_IDX_PENDING_SWAP_BEAT,
  TELEM_IDX_PHASE_CORRELATION,
  TELEM_IDX_RMS,
  TELEM_IDX_SHORT_TERM_LUFS,
  TELEM_LEFT_SCOPE_OFFSET,
  TELEM_MONO_SCOPE_OFFSET,
  TELEM_RIGHT_SCOPE_OFFSET,
  TELEM_SCOPE_LEN,
  TELEM_SPECTRUM_LEN,
  TELEM_SPECTRUM_OFFSET,
  buildWorkletPolyfillDataUrl,
  encodeWavFloat32,
  encodeWavPcm16,
  installWorkletPolyfills,
  interleaveStereo,
} from '../pkg/worklet.mjs';
export type {
  AudioWorkletModuleLoader,
  PlanarQuantum,
  PlanarWasmSource,
  WasmMemoryHandle,
  WorkletCapableAudioContext,
} from '../pkg/worklet.mjs';
