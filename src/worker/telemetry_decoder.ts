// Typed M39.5 zero-allocation binary telemetry decoder shared with `crates/tonband-wasm/src/telemetry_ext.rs`.
// Compiled from TypeScript (`src/worker/telemetry_decoder.ts`) via `tsc -p tsconfig.worker.json` into `tona/web/telemetry_decoder.js`.
(() => {
  const LEGACY_BINARY_TELEMETRY_F32_LEN = 460;
  const BINARY_TELEMETRY_F32_LEN = 768;

  const TELEM_IDX_CURRENT_BEAT = 0;
  const TELEM_IDX_BPM = 1;
  const TELEM_IDX_PEAK_L = 2;
  const TELEM_IDX_PEAK_R = 3;
  const TELEM_IDX_RMS = 4;
  const TELEM_IDX_PENDING_BAR_SWAP_BEAT = 5;
  const TELEM_IDX_LOOP_START_BEAT = 6;
  const TELEM_IDX_LOOP_LENGTH_BEATS = 7;
  const TELEM_IDX_PHASE_CORRELATION = 8;
  const TELEM_IDX_MOMENTARY_LUFS = 9;
  const TELEM_IDX_SHORT_TERM_LUFS = 10;
  const TELEM_IDX_INTEGRATED_LUFS = 11;

  const TELEM_OFFSET_MONO_SCOPE = 12;
  const TELEM_SCOPE_LEN = 128;
  const TELEM_OFFSET_LEFT_SCOPE = 140;
  const TELEM_OFFSET_RIGHT_SCOPE = 268;
  const TELEM_OFFSET_SPECTRUM = 396;
  const TELEM_SPECTRUM_LEN = 64;

  const TELEM_IDX_TRACK_METER_COUNT = 460;
  const TELEM_IDX_COMP_GR_COUNT = 461;
  const TELEM_IDX_MOD_ARC_COUNT = 462;
  const TELEM_IDX_ACTIVE_SPAN_COUNT = 463;

  const TELEM_OFFSET_TRACK_PEAKS = 464;
  const TELEM_MAX_TRACK_METERS = 32;
  const TELEM_TRACK_PEAK_STRIDE = 2;

  const TELEM_OFFSET_COMP_GR = 528;
  const TELEM_MAX_COMP_SLOTS = 16;

  const TELEM_OFFSET_MOD_ARCS = 544;
  const TELEM_MAX_MOD_ARCS = 16;
  const TELEM_MOD_ARC_STRIDE = 4;

  const TELEM_OFFSET_TRACK_EQ_SPECTRUM = 608;
  const TELEM_TRACK_EQ_SPECTRUM_LEN = 64;

  const TELEM_OFFSET_ACTIVE_SPANS = 672;
  const TELEM_MAX_ACTIVE_SPANS = 32;
  const TELEM_ACTIVE_SPAN_STRIDE = 3;

  const LUFS_SILENCE_FLOOR = -70.0;
  const MAX_TRACK_PEAK_LINEAR = 4.0;
  const DEFAULT_FALLBACK_BPM = 128.0;
  const DEFAULT_FALLBACK_LOOP_BEATS = 16.0;

  interface TelemetryCompressorSlot {
    readonly slot_key: string;
    readonly track_id: string;
    readonly slot_index: number;
    readonly node_name: string;
  }

  interface TelemetryModRoute {
    readonly source_id: string;
    readonly target_node: string;
    readonly target_track: string;
    readonly target_param: string;
    readonly depth: number;
  }

  interface TelemetryManifest {
    readonly track_ids: readonly string[];
    readonly compressor_slots: readonly TelemetryCompressorSlot[];
    readonly mod_routes: readonly TelemetryModRoute[];
    readonly selected_eq_track?: string | null;
  }

  interface DecodedModArc {
    readonly param_id: string;
    readonly modulator_name: string;
    readonly target_node: string;
    readonly target_param: string;
    readonly base_value: number;
    readonly current_value: number;
    readonly depth: number;
    readonly current_excursion: number;
  }

  interface DecodedSourceSpan {
    readonly start_byte: number;
    readonly end_byte: number;
    readonly until_beat: number;
  }

  interface DecodedTelemetryFrame {
    readonly current_beat: number;
    readonly bpm: number;
    readonly is_running: boolean;
    readonly loop_start_beat: number;
    readonly loop_length_beats: number;
    readonly pending_bar_swap_beat: number;
    readonly active_section: null;
    readonly peak_l: number;
    readonly peak_r: number;
    readonly rms_l: number;
    readonly rms_r: number;
    readonly phase_correlation: number;
    readonly cpu_load_percent: number;
    readonly momentary_lufs: number;
    readonly short_term_lufs: number;
    readonly integrated_lufs: number;
    readonly scope_samples: readonly number[];
    readonly scope_samples_l: readonly number[];
    readonly scope_samples_r: readonly number[];
    readonly spectrum_bins: readonly number[];
    readonly track_eq_spectrum_bins: readonly number[];
    readonly track_peaks: Readonly<Record<string, readonly [number, number]>>;
    readonly compressor_gr_db: Readonly<Record<string, number>>;
    readonly active_modulations: readonly DecodedModArc[];
    readonly active_source_spans: readonly DecodedSourceSpan[];
  }

  function parseTelemetryManifest(raw: unknown): TelemetryManifest | null {
    if (typeof raw !== 'string' || !raw.trim()) return null;
    try {
      const parsed = JSON.parse(raw) as Partial<TelemetryManifest>;
      if (!parsed || typeof parsed !== 'object') return null;
      return {
        track_ids: Array.isArray(parsed.track_ids) ? parsed.track_ids.map(String) : [],
        compressor_slots: Array.isArray(parsed.compressor_slots) ? parsed.compressor_slots : [],
        mod_routes: Array.isArray(parsed.mod_routes) ? parsed.mod_routes : [],
        selected_eq_track: typeof parsed.selected_eq_track === 'string' ? parsed.selected_eq_track : null,
      };
    } catch (err) {
      console.warn('[TelemetryDecoder] Failed to parse manifest JSON:', err);
      return null;
    }
  }

  function computeScopePhaseCorrelation(left: readonly number[], right: readonly number[]): number {
    const n = Math.min(left.length, right.length);
    let sumL2 = 0.0;
    let sumR2 = 0.0;
    let sumLR = 0.0;
    for (let i = 0; i < n; i++) {
      const l = left[i];
      const r = right[i];
      sumL2 += l * l;
      sumR2 += r * r;
      sumLR += l * r;
    }
    if (sumL2 + sumR2 <= 1e-12) return 1.0;
    const denom = Math.sqrt(sumL2 * sumR2);
    if (denom <= 1e-12) return 0.0;
    return Math.max(-1.0, Math.min(1.0, sumLR / denom));
  }

  function decodeBinaryTelemetryF32(
    f32: Float32Array,
    isRunning: boolean,
    manifest: TelemetryManifest | null = null,
    cpuLoadPercent = 0.0,
  ): DecodedTelemetryFrame {
    const safe = (idx: number, fallback = 0.0): number => {
      const v = idx < f32.length ? f32[idx] : fallback;
      return Number.isFinite(v) ? v : fallback;
    };
    const sliceFinite = (offset: number, count: number): number[] => {
      const out = new Array<number>(count);
      for (let i = 0; i < count; i++) out[i] = safe(offset + i, 0.0);
      return out;
    };

    const hasExtended = f32.length >= BINARY_TELEMETRY_F32_LEN;
    const rawBpm = safe(TELEM_IDX_BPM, DEFAULT_FALLBACK_BPM);
    const rawLoopLen = safe(TELEM_IDX_LOOP_LENGTH_BEATS, DEFAULT_FALLBACK_LOOP_BEATS);
    const rms = safe(TELEM_IDX_RMS, 0.0);
    const scopeMono = sliceFinite(TELEM_OFFSET_MONO_SCOPE, TELEM_SCOPE_LEN);
    const scopeL = sliceFinite(TELEM_OFFSET_LEFT_SCOPE, TELEM_SCOPE_LEN);
    const scopeR = sliceFinite(TELEM_OFFSET_RIGHT_SCOPE, TELEM_SCOPE_LEN);
    const spectrum = sliceFinite(TELEM_OFFSET_SPECTRUM, TELEM_SPECTRUM_LEN);

    const rawCorr = safe(TELEM_IDX_PHASE_CORRELATION, 0.0);
    const phaseCorrelation =
      hasExtended || Math.abs(rawCorr) > 1e-6
        ? Math.max(-1.0, Math.min(1.0, rawCorr))
        : computeScopePhaseCorrelation(scopeL, scopeR);

    const momentaryLufs = hasExtended
      ? Math.max(LUFS_SILENCE_FLOOR, Math.min(6.0, safe(TELEM_IDX_MOMENTARY_LUFS, LUFS_SILENCE_FLOOR)))
      : LUFS_SILENCE_FLOOR;
    const shortTermLufs = hasExtended
      ? Math.max(LUFS_SILENCE_FLOOR, Math.min(6.0, safe(TELEM_IDX_SHORT_TERM_LUFS, LUFS_SILENCE_FLOOR)))
      : LUFS_SILENCE_FLOOR;
    const integratedLufs = hasExtended
      ? Math.max(LUFS_SILENCE_FLOOR, Math.min(6.0, safe(TELEM_IDX_INTEGRATED_LUFS, LUFS_SILENCE_FLOOR)))
      : LUFS_SILENCE_FLOOR;

    const trackPeaks: Record<string, readonly [number, number]> = {};
    const compressorGrDb: Record<string, number> = {};
    const activeModulations: DecodedModArc[] = [];
    const activeSourceSpans: DecodedSourceSpan[] = [];
    let trackEqSpectrum: number[] = [];

    if (hasExtended) {
      const trackCount = Math.min(
        TELEM_MAX_TRACK_METERS,
        Math.max(0, Math.round(safe(TELEM_IDX_TRACK_METER_COUNT, 0.0))),
      );
      for (let i = 0; i < trackCount; i++) {
        const tid = manifest?.track_ids[i] ?? `track_${i}`;
        const base = TELEM_OFFSET_TRACK_PEAKS + i * TELEM_TRACK_PEAK_STRIDE;
        trackPeaks[tid] = [
          Math.max(0.0, Math.min(MAX_TRACK_PEAK_LINEAR, safe(base, 0.0))),
          Math.max(0.0, Math.min(MAX_TRACK_PEAK_LINEAR, safe(base + 1, 0.0))),
        ];
      }

      const compCount = Math.min(
        TELEM_MAX_COMP_SLOTS,
        Math.max(0, Math.round(safe(TELEM_IDX_COMP_GR_COUNT, 0.0))),
      );
      for (let i = 0; i < compCount; i++) {
        const slot = manifest?.compressor_slots[i];
        const slotKey = slot?.slot_key ?? `comp_${i}`;
        const grDb = Math.max(0.0, safe(TELEM_OFFSET_COMP_GR + i, 0.0));
        compressorGrDb[slotKey] = grDb;
        if (slot && slot.node_name && slot.node_name !== slotKey) {
          compressorGrDb[slot.node_name] = grDb;
        }
      }

      const modCount = Math.min(
        TELEM_MAX_MOD_ARCS,
        Math.max(0, Math.round(safe(TELEM_IDX_MOD_ARC_COUNT, 0.0))),
      );
      for (let i = 0; i < modCount; i++) {
        const route = manifest?.mod_routes[i];
        const base = TELEM_OFFSET_MOD_ARCS + i * TELEM_MOD_ARC_STRIDE;
        const targetTrack = route?.target_track ?? `track_${i}`;
        const targetParam = route?.target_param ?? 'cutoff';
        activeModulations.push({
          param_id: `${targetTrack}.${targetParam}`,
          modulator_name: route?.source_id ?? `LFO ${i + 1}`,
          target_node: route?.target_node ?? targetTrack,
          target_param: targetParam,
          base_value: safe(base, 0.5),
          current_value: safe(base + 1, 0.5),
          depth: safe(base + 2, route?.depth ?? 0.0),
          current_excursion: safe(base + 3, 0.0),
        });
      }

      trackEqSpectrum = sliceFinite(TELEM_OFFSET_TRACK_EQ_SPECTRUM, TELEM_TRACK_EQ_SPECTRUM_LEN);

      const spanCount = Math.min(
        TELEM_MAX_ACTIVE_SPANS,
        Math.max(0, Math.round(safe(TELEM_IDX_ACTIVE_SPAN_COUNT, 0.0))),
      );
      for (let i = 0; i < spanCount; i++) {
        const base = TELEM_OFFSET_ACTIVE_SPANS + i * TELEM_ACTIVE_SPAN_STRIDE;
        const startByte = Math.round(safe(base, 0.0));
        const endByte = Math.round(safe(base + 1, 0.0));
        const untilBeat = safe(base + 2, 0.0);
        if (endByte > startByte) {
          activeSourceSpans.push({ start_byte: startByte, end_byte: endByte, until_beat: untilBeat });
        }
      }
    }

    return {
      current_beat: safe(TELEM_IDX_CURRENT_BEAT, 0.0),
      bpm: rawBpm > 0.0 ? rawBpm : DEFAULT_FALLBACK_BPM,
      is_running: isRunning,
      loop_start_beat: Math.max(0.0, safe(TELEM_IDX_LOOP_START_BEAT, 0.0)),
      loop_length_beats: rawLoopLen > 0.0 ? rawLoopLen : DEFAULT_FALLBACK_LOOP_BEATS,
      pending_bar_swap_beat: safe(TELEM_IDX_PENDING_BAR_SWAP_BEAT, -1.0),
      active_section: null,
      peak_l: Math.max(0.0, Math.min(MAX_TRACK_PEAK_LINEAR, safe(TELEM_IDX_PEAK_L, 0.0))),
      peak_r: Math.max(0.0, Math.min(MAX_TRACK_PEAK_LINEAR, safe(TELEM_IDX_PEAK_R, 0.0))),
      rms_l: rms,
      rms_r: rms,
      phase_correlation: phaseCorrelation,
      cpu_load_percent: Number.isFinite(cpuLoadPercent)
        ? Math.max(0.0, Math.min(100.0, cpuLoadPercent))
        : 0.0,
      momentary_lufs: momentaryLufs,
      short_term_lufs: shortTermLufs,
      integrated_lufs: integratedLufs,
      scope_samples: scopeMono,
      scope_samples_l: scopeL,
      scope_samples_r: scopeR,
      spectrum_bins: spectrum,
      track_eq_spectrum_bins: trackEqSpectrum,
      track_peaks: trackPeaks,
      compressor_gr_db: compressorGrDb,
      active_modulations: activeModulations,
      active_source_spans: activeSourceSpans,
    };
  }

  function formatBinaryTelemetryToJson(
    f32: Float32Array,
    isRunning: boolean,
    manifest: TelemetryManifest | null = null,
    cpuLoadPercent = 0.0,
  ): string {
    return JSON.stringify(decodeBinaryTelemetryF32(f32, isRunning, manifest, cpuLoadPercent));
  }

  const telemetryDecoderApi = {
    LEGACY_BINARY_TELEMETRY_F32_LEN,
    BINARY_TELEMETRY_F32_LEN,
    TELEM_IDX_CURRENT_BEAT,
    TELEM_IDX_BPM,
    TELEM_IDX_PEAK_L,
    TELEM_IDX_PEAK_R,
    TELEM_IDX_RMS,
    TELEM_IDX_PENDING_BAR_SWAP_BEAT,
    TELEM_IDX_LOOP_START_BEAT,
    TELEM_IDX_LOOP_LENGTH_BEATS,
    TELEM_IDX_PHASE_CORRELATION,
    TELEM_IDX_MOMENTARY_LUFS,
    TELEM_IDX_SHORT_TERM_LUFS,
    TELEM_IDX_INTEGRATED_LUFS,
    TELEM_OFFSET_MONO_SCOPE,
    TELEM_SCOPE_LEN,
    TELEM_OFFSET_LEFT_SCOPE,
    TELEM_OFFSET_RIGHT_SCOPE,
    TELEM_OFFSET_SPECTRUM,
    TELEM_SPECTRUM_LEN,
    TELEM_IDX_TRACK_METER_COUNT,
    TELEM_IDX_COMP_GR_COUNT,
    TELEM_IDX_MOD_ARC_COUNT,
    TELEM_IDX_ACTIVE_SPAN_COUNT,
    TELEM_OFFSET_TRACK_PEAKS,
    TELEM_MAX_TRACK_METERS,
    TELEM_TRACK_PEAK_STRIDE,
    TELEM_OFFSET_COMP_GR,
    TELEM_MAX_COMP_SLOTS,
    TELEM_OFFSET_MOD_ARCS,
    TELEM_MAX_MOD_ARCS,
    TELEM_MOD_ARC_STRIDE,
    TELEM_OFFSET_TRACK_EQ_SPECTRUM,
    TELEM_TRACK_EQ_SPECTRUM_LEN,
    TELEM_OFFSET_ACTIVE_SPANS,
    TELEM_MAX_ACTIVE_SPANS,
    TELEM_ACTIVE_SPAN_STRIDE,
    LUFS_SILENCE_FLOOR,
    MAX_TRACK_PEAK_LINEAR,
    parseTelemetryManifest,
    decodeBinaryTelemetryF32,
    formatBinaryTelemetryToJson,
  } as const;

  type GlobalTelemetryDecoderScope = typeof globalThis & {
    TonaTelemetryDecoder?: typeof telemetryDecoderApi;
  };

  if (typeof globalThis !== 'undefined') {
    (globalThis as GlobalTelemetryDecoderScope).TonaTelemetryDecoder = telemetryDecoderApi;
  }
})();
