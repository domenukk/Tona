/**
 * Zero-allocation `AudioWorklet` planar rendering helpers, `AudioWorkletGlobalScope` runtime
 * polyfills, binary telemetry layout constants, and RIFF/WAVE PCM16 / Float32 encoders for
 * `tonband`.
 *
 * Designed to run without DOM or Node-specific ambient globals across browser main threads,
 * `AudioWorkletGlobalScope`, Web Workers, Electron, and Node.js (`>= 20`).
 */

const BYTES_PER_INT16 = 2;
const BYTES_PER_FLOAT32 = 4;
const FLOAT32_ALIGN_MASK = BYTES_PER_FLOAT32 - 1;
const BITS_PER_PCM16 = 16;
const BITS_PER_FLOAT32 = 32;
const DEFAULT_WAV_CHANNELS = 2;
const MIN_WAV_CHANNELS = 1;
const MAX_WAV_CHANNELS = 32;
const MIN_WAV_SAMPLE_RATE_HZ = 1;
const MAX_WAV_SAMPLE_RATE_HZ = 768_000;
const MAX_UINT32 = 0xffff_ffff;

const WAV_FORMAT_PCM = 1;
const WAV_FORMAT_IEEE_FLOAT = 3;
const WAV_FMT_CHUNK_BODY_BYTES = 16;
const WAV_FACT_CHUNK_BODY_BYTES = 4;
const WAV_PCM16_HEADER_BYTES = 44;
const WAV_FLOAT32_HEADER_BYTES = 56;
const WAV_RIFF_PREFIX_BYTES = 8;

const PCM16_MAX_POSITIVE = 32_767;
const PCM16_MIN_NEGATIVE = -32_768;
const PCM16_NEGATIVE_MAGNITUDE = 32_768;

const SEED_WORD_COUNT = 2;
const FALLBACK_SEED_A = 0x9e37_79b9;
const FALLBACK_SEED_B = 0x517c_c1b7;
const UINT32_MODULUS = 0x1_0000_0000;
const STEREO_CHANNEL_STRIDE = 2;

const ASCII_RIFF = [0x52, 0x49, 0x46, 0x46] as const;
const ASCII_WAVE = [0x57, 0x41, 0x56, 0x45] as const;
const ASCII_FMT = [0x66, 0x6d, 0x74, 0x20] as const;
const ASCII_FACT = [0x66, 0x61, 0x63, 0x74] as const;
const ASCII_DATA = [0x64, 0x61, 0x74, 0x61] as const;

const EMPTY_FLOAT32 = new Float32Array(0);

/** Fixed float length (`768`) written by `WasmAudioRuntime.capture_telemetry_in_place()`. */
export const BINARY_TELEMETRY_F32_LEN = 768;
/** Telemetry index `[0]`: wrapped playhead position in quarter-note beats. */
export const TELEM_IDX_CURRENT_BEAT = 0;
/** Telemetry index `[1]`: active transport tempo in beats per minute. */
export const TELEM_IDX_BPM = 1;
/** Telemetry index `[2]`: peak linear amplitude of the left channel. */
export const TELEM_IDX_PEAK_L = 2;
/** Telemetry index `[3]`: peak linear amplitude of the right channel. */
export const TELEM_IDX_PEAK_R = 3;
/** Telemetry index `[4]`: stereo block RMS linear amplitude. */
export const TELEM_IDX_RMS = 4;
/** Telemetry index `[5]`: pending bar-quantized swap beat (`-1` when none). */
export const TELEM_IDX_PENDING_SWAP_BEAT = 5;
/** Telemetry index `[6]`: active loop window start beat. */
export const TELEM_IDX_LOOP_START_BEAT = 6;
/** Telemetry index `[7]`: active loop window length in beats. */
export const TELEM_IDX_LOOP_LEN_BEATS = 7;
/** Telemetry index `[8]`: stereo phase correlation in `[-1, +1]`. */
export const TELEM_IDX_PHASE_CORRELATION = 8;
/** Telemetry index `[9]`: ITU-R BS.1770-4 momentary loudness (400 ms, LUFS). */
export const TELEM_IDX_MOMENTARY_LUFS = 9;
/** Telemetry index `[10]`: ITU-R BS.1770-4 short-term loudness (3 s, LUFS). */
export const TELEM_IDX_SHORT_TERM_LUFS = 10;
/** Telemetry index `[11]`: ITU-R BS.1770-4 integrated loudness (LUFS). */
export const TELEM_IDX_INTEGRATED_LUFS = 11;
/** Start index (`12`) of the 128-sample mono oscilloscope slice. */
export const TELEM_MONO_SCOPE_OFFSET = 12;
/** Sample count (`128`) of each oscilloscope slice (`mono`, `left`, `right`). */
export const TELEM_SCOPE_LEN = 128;
/** Start index (`140`) of the 128-sample left oscilloscope slice. */
export const TELEM_LEFT_SCOPE_OFFSET = 140;
/** Start index (`268`) of the 128-sample right oscilloscope slice. */
export const TELEM_RIGHT_SCOPE_OFFSET = 268;
/** Start index (`396`) of the 64-bin normalized `[0, 1]` master FFT spectrum slice. */
export const TELEM_SPECTRUM_OFFSET = 396;
/** Bin count (`64`) of the normalized master FFT spectrum slice. */
export const TELEM_SPECTRUM_LEN = 64;

/**
 * Structural handle matching `WebAssembly.Memory` (and Node's `WasmMemoryLike`) without
 * requiring `lib.dom.d.ts` in pure Node.js or `AudioWorklet` TypeScript configs.
 */
export interface WasmMemoryHandle {
  readonly buffer: ArrayBufferLike;
}

/**
 * Common zero-copy planar rendering contract implemented out-of-the-box by `WasmModularGraph`,
 * `WasmAudioEngine`, and `WasmAudioRuntime`.
 */
export interface PlanarWasmSource {
  render_planar_in_place(frames: number): number;
  planar_left_ptr(): number;
  planar_right_ptr(): number;
  max_planar_frames(): number;
}

/**
 * Borrowed left/right planar views over WebAssembly linear memory returned by
 * {@link PlanarRenderView.renderQuantum}.
 *
 * The returned object and its `left`/`right` `Float32Array` views are reused across calls to
 * avoid allocations on the audio thread; copy out samples before the next render call if you
 * need to retain them across blocks.
 */
export interface PlanarQuantum {
  readonly left: Float32Array;
  readonly right: Float32Array;
  readonly frames: number;
}

interface MutablePlanarQuantum {
  left: Float32Array;
  right: Float32Array;
  frames: number;
}

/**
 * Minimal structural `AudioWorklet` module loader interface accepted by
 * {@link installWorkletPolyfills}.
 */
export interface AudioWorkletModuleLoader {
  addModule(moduleURL: string): Promise<void>;
}

/**
 * Minimal structural `AudioContext` / `OfflineAudioContext` interface accepted by
 * {@link installWorkletPolyfills} without requiring `lib.dom.d.ts`.
 */
export interface WorkletCapableAudioContext {
  readonly audioWorklet: AudioWorkletModuleLoader;
}

/**
 * Zero-allocation stereo planar render helper for driving `WasmModularGraph`, `WasmAudioEngine`,
 * or `WasmAudioRuntime` inside an `AudioWorkletProcessor`, Web Worker, or Node.js render loop.
 *
 * Caches `Float32Array` left/right views over WebAssembly linear memory and automatically
 * rebuilds them whenever `memory.buffer` is replaced (after `WebAssembly.Memory.grow`), planar
 * buffer pointers shift, or the block size changes. Steady-state 128-frame `process()` callbacks
 * perform zero JavaScript object allocations.
 */
export class PlanarRenderView {
  private readonly source: PlanarWasmSource;
  private readonly memory: WasmMemoryHandle;
  private cachedBuffer: ArrayBufferLike | null = null;
  private cachedLeftPtr = -1;
  private cachedRightPtr = -1;
  private cachedFrames = 0;
  private leftView: Float32Array = EMPTY_FLOAT32;
  private rightView: Float32Array = EMPTY_FLOAT32;
  private readonly quantumSlot: MutablePlanarQuantum = {
    left: EMPTY_FLOAT32,
    right: EMPTY_FLOAT32,
    frames: 0,
  };

  constructor(source: PlanarWasmSource, memory: WasmMemoryHandle) {
    this.source = source;
    this.memory = memory;
  }

  /** Maximum frame count rendered per single `render_planar_in_place` call (`4096`). */
  get maxPlanarFrames(): number {
    return this.source.max_planar_frames();
  }

  /** Clears cached typed-array views (call before discarding or freeing the WASM source). */
  invalidate(): void {
    this.cachedBuffer = null;
    this.cachedLeftPtr = -1;
    this.cachedRightPtr = -1;
    this.cachedFrames = 0;
    this.leftView = EMPTY_FLOAT32;
    this.rightView = EMPTY_FLOAT32;
    this.quantumSlot.left = EMPTY_FLOAT32;
    this.quantumSlot.right = EMPTY_FLOAT32;
    this.quantumSlot.frames = 0;
  }

  /**
   * Renders a single block of up to `maxPlanarFrames` stereo frames in place and returns
   * reusable `Float32Array` views directly over WebAssembly linear memory.
   */
  renderQuantum(frames: number): PlanarQuantum {
    if (!Number.isFinite(frames)) {
      throw new RangeError(`renderQuantum expected a finite frame count, got ${String(frames)}`);
    }
    const clampedRequest = Math.min(Math.max(0, Math.trunc(frames)), this.resolveMaxChunkFrames());
    if (clampedRequest === 0) {
      this.quantumSlot.left = EMPTY_FLOAT32;
      this.quantumSlot.right = EMPTY_FLOAT32;
      this.quantumSlot.frames = 0;
      return this.quantumSlot;
    }
    const rendered = this.validateRenderedFrames(
      this.source.render_planar_in_place(clampedRequest),
      clampedRequest,
    );
    if (rendered === 0) {
      this.quantumSlot.left = EMPTY_FLOAT32;
      this.quantumSlot.right = EMPTY_FLOAT32;
      this.quantumSlot.frames = 0;
      return this.quantumSlot;
    }
    this.refreshViewsAfterRender(rendered);
    this.quantumSlot.left = this.leftView;
    this.quantumSlot.right = this.rightView;
    this.quantumSlot.frames = rendered;
    return this.quantumSlot;
  }

  /**
   * Renders `Math.min(leftOut.length, rightOut.length)` stereo frames directly into caller
   * planar buffers, automatically chunking requests larger than `maxPlanarFrames` (`4096`).
   *
   * Safe for mono output buses where `rightOut === leftOut`.
   */
  renderInto(leftOut: Float32Array, rightOut: Float32Array): number {
    const totalFrames = Math.min(leftOut.length, rightOut.length);
    if (totalFrames === 0) {
      return 0;
    }
    const maxChunk = this.resolveMaxChunkFrames();
    const copyRight = rightOut !== leftOut;
    let written = 0;

    while (written < totalFrames) {
      const requested = Math.min(totalFrames - written, maxChunk);
      const rendered = this.validateRenderedFrames(
        this.source.render_planar_in_place(requested),
        requested,
      );
      if (rendered === 0) {
        leftOut.fill(0, written, totalFrames);
        if (copyRight) {
          rightOut.fill(0, written, totalFrames);
        }
        break;
      }
      this.refreshViewsAfterRender(rendered);
      leftOut.set(this.leftView, written);
      if (copyRight) {
        rightOut.set(this.rightView, written);
      }
      written += rendered;
    }
    return written;
  }

  /**
   * Renders `Math.floor(interleavedOut.length / 2)` stereo frames into a pre-allocated
   * interleaved `[L0, R0, L1, R1, ...]` buffer with automatic chunking and zero steady-state
   * JS object allocations. Any trailing odd element is zeroed. Returns the number of stereo
   * frames written.
   */
  renderInterleavedInto(interleavedOut: Float32Array): number {
    const totalFrames = Math.floor(interleavedOut.length / STEREO_CHANNEL_STRIDE);
    const alignedSamples = totalFrames * STEREO_CHANNEL_STRIDE;
    if (alignedSamples < interleavedOut.length) {
      interleavedOut.fill(0, alignedSamples);
    }
    if (totalFrames === 0) {
      return 0;
    }
    const maxChunk = this.resolveMaxChunkFrames();
    let written = 0;

    while (written < totalFrames) {
      const requested = Math.min(totalFrames - written, maxChunk);
      const rendered = this.validateRenderedFrames(
        this.source.render_planar_in_place(requested),
        requested,
      );
      if (rendered === 0) {
        interleavedOut.fill(
          0,
          written * STEREO_CHANNEL_STRIDE,
          totalFrames * STEREO_CHANNEL_STRIDE,
        );
        break;
      }
      this.refreshViewsAfterRender(rendered);
      const left = this.leftView;
      const right = this.rightView;
      let dstIdx = written * STEREO_CHANNEL_STRIDE;
      for (let i = 0; i < rendered; i += 1) {
        interleavedOut[dstIdx] = left[i] ?? 0;
        interleavedOut[dstIdx + 1] = right[i] ?? 0;
        dstIdx += STEREO_CHANNEL_STRIDE;
      }
      written += rendered;
    }
    return written;
  }

  private resolveMaxChunkFrames(): number {
    const reported = Math.trunc(this.source.max_planar_frames());
    if (!Number.isFinite(reported) || reported <= 0) {
      throw new RangeError(
        `PlanarWasmSource.max_planar_frames() returned invalid size ${String(reported)}`,
      );
    }
    return reported;
  }

  private validateRenderedFrames(rendered: number, requested: number): number {
    if (!Number.isInteger(rendered) || rendered < 0 || rendered > requested) {
      throw new RangeError(
        `PlanarWasmSource.render_planar_in_place(${String(requested)}) returned invalid frame count ${String(rendered)}`,
      );
    }
    return rendered;
  }

  private validatePlanarPtr(
    rawPtr: number,
    bufferByteLength: number,
    frames: number,
    methodName: string,
  ): number {
    if (!Number.isFinite(rawPtr)) {
      throw new RangeError(
        `PlanarWasmSource.${methodName}() returned non-finite pointer ${String(rawPtr)}`,
      );
    }
    const ptr = rawPtr >>> 0;
    if ((ptr & FLOAT32_ALIGN_MASK) !== 0) {
      throw new RangeError(
        `PlanarWasmSource.${methodName}() returned unaligned byte offset ${String(ptr)}`,
      );
    }
    if (ptr > bufferByteLength || frames > (bufferByteLength - ptr) / BYTES_PER_FLOAT32) {
      throw new RangeError(
        `PlanarWasmSource.${methodName}() slice [offset=${String(ptr)}, frames=${String(frames)}] exceeds linear memory (${String(bufferByteLength)} bytes)`,
      );
    }
    return ptr;
  }

  private refreshViewsAfterRender(frames: number): void {
    const rawBuffer = this.memory.buffer;
    const byteLength = rawBuffer.byteLength;
    const leftPtr = this.validatePlanarPtr(
      this.source.planar_left_ptr(),
      byteLength,
      frames,
      'planar_left_ptr',
    );
    const rightPtr = this.validatePlanarPtr(
      this.source.planar_right_ptr(),
      byteLength,
      frames,
      'planar_right_ptr',
    );
    if (
      rawBuffer !== this.cachedBuffer ||
      leftPtr !== this.cachedLeftPtr ||
      rightPtr !== this.cachedRightPtr ||
      frames !== this.cachedFrames
    ) {
      const nextLeft = new Float32Array(rawBuffer, leftPtr, frames);
      const nextRight = new Float32Array(rawBuffer, rightPtr, frames);
      this.cachedBuffer = rawBuffer;
      this.cachedLeftPtr = leftPtr;
      this.cachedRightPtr = rightPtr;
      this.cachedFrames = frames;
      this.leftView = nextLeft;
      this.rightView = nextRight;
    }
  }
}

function fillEntropyWords(words: Uint32Array): void {
  if ('crypto' in globalThis) {
    const cryptoObj: unknown = Reflect.get(globalThis, 'crypto');
    if (typeof cryptoObj === 'object' && cryptoObj !== null) {
      const getRandomValuesFn: unknown = Reflect.get(cryptoObj, 'getRandomValues');
      if (typeof getRandomValuesFn === 'function') {
        Reflect.apply(getRandomValuesFn, cryptoObj, [words]);
        return;
      }
    }
  }
  const now = Date.now();
  words[0] =
    ((now & MAX_UINT32) ^ Math.floor(Math.random() * UINT32_MODULUS) ^ FALLBACK_SEED_A) >>> 0;
  words[1] =
    (((now >>> 16) & 0xffff) ^ Math.floor(Math.random() * UINT32_MODULUS) ^ FALLBACK_SEED_B) >>> 0;
}

function resolvePolyfillSeeds(seed?: readonly [number, number]): readonly [number, number] {
  if (seed !== undefined) {
    const raw0 = seed[0];
    const raw1 = seed[1];
    if (!Number.isFinite(raw0) || !Number.isFinite(raw1)) {
      throw new RangeError(
        `Worklet polyfill seed words must be finite numbers, got [${String(raw0)}, ${String(raw1)}]`,
      );
    }
    const norm0 = Math.trunc(raw0) >>> 0;
    const norm1 = Math.trunc(raw1) >>> 0;
    if (norm0 === 0 && norm1 === 0) {
      return [FALLBACK_SEED_A, FALLBACK_SEED_B];
    }
    return [norm0, norm1];
  }
  const words = new Uint32Array(SEED_WORD_COUNT);
  fillEntropyWords(words);
  const s0 = ((words[0] ?? 0) || FALLBACK_SEED_A) >>> 0;
  const s1 = ((words[1] ?? 0) || FALLBACK_SEED_B) >>> 0;
  return [s0, s1];
}

function buildWorkletPolyfillScript(seed0: number, seed1: number): string {
  const mixA = (seed1 ^ FALLBACK_SEED_A) >>> 0;
  const mixB = (seed0 ^ FALLBACK_SEED_B) >>> 0;
  return `(() => {
  if (typeof globalThis.TextDecoder === 'undefined') {
    globalThis.TextDecoder = class TextDecoderPolyfill {
      constructor(_label = 'utf-8', options = undefined) {
        this.encoding = 'utf-8';
        this.fatal = Boolean(options && options.fatal);
        this.ignoreBOM = Boolean(options && options.ignoreBOM);
      }
      decode(input) {
        if (!input) return '';
        const u8 = input instanceof Uint8Array
          ? input
          : ArrayBuffer.isView(input)
            ? new Uint8Array(input.buffer, input.byteOffset, input.byteLength)
            : new Uint8Array(input);
        let i = 0;
        if (
          !this.ignoreBOM &&
          u8.length >= 3 &&
          u8[0] === 0xef &&
          u8[1] === 0xbb &&
          u8[2] === 0xbf
        ) {
          i = 3;
        }
        let out = '';
        const chunk = [];
        const failOrReplace = () => {
          if (this.fatal) {
            throw new TypeError('Invalid RFC 3629 UTF-8 byte sequence');
          }
          chunk.push(0xfffd);
        };
        while (i < u8.length) {
          const b0 = u8[i];
          if (b0 < 0x80) {
            chunk.push(b0);
            i += 1;
          } else if (b0 >= 0xc2 && b0 <= 0xdf) {
            if (i + 1 >= u8.length) {
              failOrReplace();
              i += 1;
            } else {
              const b1 = u8[i + 1];
              if ((b1 & 0xc0) !== 0x80) {
                failOrReplace();
                i += 1;
              } else {
                chunk.push(((b0 & 0x1f) << 6) | (b1 & 0x3f));
                i += 2;
              }
            }
          } else if (b0 >= 0xe0 && b0 <= 0xef) {
            if (i + 2 >= u8.length) {
              failOrReplace();
              i += 1;
            } else {
              const b1 = u8[i + 1];
              const b2 = u8[i + 2];
              const validCont = (b1 & 0xc0) === 0x80 && (b2 & 0xc0) === 0x80;
              const overlong = b0 === 0xe0 && b1 < 0xa0;
              const surrogate = b0 === 0xed && b1 >= 0xa0;
              if (!validCont || overlong || surrogate) {
                failOrReplace();
                i += 1;
              } else {
                chunk.push(((b0 & 0x0f) << 12) | ((b1 & 0x3f) << 6) | (b2 & 0x3f));
                i += 3;
              }
            }
          } else if (b0 >= 0xf0 && b0 <= 0xf4) {
            if (i + 3 >= u8.length) {
              failOrReplace();
              i += 1;
            } else {
              const b1 = u8[i + 1];
              const b2 = u8[i + 2];
              const b3 = u8[i + 3];
              const validCont =
                (b1 & 0xc0) === 0x80 && (b2 & 0xc0) === 0x80 && (b3 & 0xc0) === 0x80;
              const overlong = b0 === 0xf0 && b1 < 0x90;
              const outOfRange = b0 === 0xf4 && b1 > 0x8f;
              if (!validCont || overlong || outOfRange) {
                failOrReplace();
                i += 1;
              } else {
                const cp =
                  (((b0 & 0x07) << 18) |
                    ((b1 & 0x3f) << 12) |
                    ((b2 & 0x3f) << 6) |
                    (b3 & 0x3f)) -
                  0x10000;
                chunk.push(0xd800 + (cp >> 10), 0xdc00 + (cp & 0x3ff));
                i += 4;
              }
            }
          } else {
            failOrReplace();
            i += 1;
          }
          if (chunk.length >= 2048) {
            out += String.fromCharCode(...chunk);
            chunk.length = 0;
          }
        }
        if (chunk.length > 0) {
          out += String.fromCharCode(...chunk);
        }
        return out;
      }
    };
  }

  if (typeof globalThis.TextEncoder === 'undefined') {
    globalThis.TextEncoder = class TextEncoderPolyfill {
      constructor() {
        this.encoding = 'utf-8';
      }
      encodeInto(str, dest) {
        const s = String(str ?? '');
        const limit = dest.length;
        let read = 0;
        let written = 0;
        while (read < s.length) {
          const c = s.charCodeAt(read);
          if (c < 0x80) {
            if (written + 1 > limit) break;
            dest[written] = c;
            written += 1;
            read += 1;
          } else if (c < 0x800) {
            if (written + 2 > limit) break;
            dest[written] = 0xc0 | (c >> 6);
            dest[written + 1] = 0x80 | (c & 0x3f);
            written += 2;
            read += 1;
          } else if (c >= 0xd800 && c <= 0xdbff) {
            if (read + 1 < s.length) {
              const c2 = s.charCodeAt(read + 1);
              if (c2 >= 0xdc00 && c2 <= 0xdfff) {
                if (written + 4 > limit) break;
                const cp = 0x10000 + (((c & 0x3ff) << 10) | (c2 & 0x3ff));
                dest[written] = 0xf0 | (cp >> 18);
                dest[written + 1] = 0x80 | ((cp >> 12) & 0x3f);
                dest[written + 2] = 0x80 | ((cp >> 6) & 0x3f);
                dest[written + 3] = 0x80 | (cp & 0x3f);
                written += 4;
                read += 2;
                continue;
              }
            }
            if (written + 3 > limit) break;
            dest[written] = 0xef;
            dest[written + 1] = 0xbf;
            dest[written + 2] = 0xbd;
            written += 3;
            read += 1;
          } else if (c >= 0xdc00 && c <= 0xdfff) {
            if (written + 3 > limit) break;
            dest[written] = 0xef;
            dest[written + 1] = 0xbf;
            dest[written + 2] = 0xbd;
            written += 3;
            read += 1;
          } else {
            if (written + 3 > limit) break;
            dest[written] = 0xe0 | (c >> 12);
            dest[written + 1] = 0x80 | ((c >> 6) & 0x3f);
            dest[written + 2] = 0x80 | (c & 0x3f);
            written += 3;
            read += 1;
          }
        }
        return { read, written };
      }
      encode(str = '') {
        const s = String(str);
        const scratch = new Uint8Array(s.length * 3);
        const result = this.encodeInto(s, scratch);
        return scratch.slice(0, result.written);
      }
    };
  }

  if (
    typeof globalThis.crypto === 'undefined' ||
    typeof globalThis.crypto.getRandomValues !== 'function'
  ) {
    const MASK_64 = 0xffffffffffffffffn;
    let s0 = ((BigInt(${String(seed0)}) << 32n) | BigInt(${String(mixA)})) & MASK_64;
    let s1 = ((BigInt(${String(seed1)}) << 32n) | BigInt(${String(mixB)})) & MASK_64;
    if (s0 === 0n && s1 === 0n) {
      s0 = 0x9e3779b97f4a7c15n;
      s1 = 0xbf58476d1ce4e5b9n;
    }
    const nextWord64 = () => {
      let x = s0;
      const y = s1;
      s0 = y;
      x = (x ^ ((x << 23n) & MASK_64)) & MASK_64;
      s1 = (x ^ (x >> 17n) ^ y ^ (y >> 26n)) & MASK_64;
      return (s1 + y) & MASK_64;
    };
    const fillRandomValues = (buf) => {
      if (!ArrayBuffer.isView(buf)) {
        throw new TypeError('crypto.getRandomValues expects an ArrayBufferView');
      }
      if (buf.byteLength > 65536) {
        throw new Error('QuotaExceededError: crypto.getRandomValues byteLength > 65536');
      }
      const u8 = new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength);
      let offset = 0;
      while (offset < u8.length) {
        let word = nextWord64();
        for (let b = 0; b < 8 && offset < u8.length; b += 1) {
          u8[offset] = Number(word & 0xffn);
          word >>= 8n;
          offset += 1;
        }
      }
      return buf;
    };
    if (typeof globalThis.crypto === 'undefined') {
      globalThis.crypto = { getRandomValues: fillRandomValues };
    } else {
      globalThis.crypto.getRandomValues = fillRandomValues;
    }
  }
})();
`;
}

/**
 * Builds a self-contained `data:text/javascript` module URL that installs RFC 3629 1–4 byte
 * UTF-8 + surrogate-pair `TextDecoder` / `TextEncoder` (`encodeInto`) and `xorshift128+`
 * `crypto.getRandomValues` polyfills inside `AudioWorkletGlobalScope` when missing.
 *
 * Browsers that already expose those globals natively leave them untouched. Pass an optional
 * 2x32-bit `seed` for deterministic PRNG initialization; otherwise seeds are drawn from
 * `globalThis.crypto.getRandomValues`.
 */
export function buildWorkletPolyfillDataUrl(seed?: readonly [number, number]): string {
  const [seed0, seed1] = resolvePolyfillSeeds(seed);
  const script = buildWorkletPolyfillScript(seed0, seed1);
  return `data:text/javascript;charset=utf-8,${encodeURIComponent(script)}`;
}

/**
 * Loads the `TextDecoder`, `TextEncoder`, and `crypto.getRandomValues` polyfill module into
 * `audioContext.audioWorklet` before registering a `tonband` `AudioWorkletProcessor`.
 *
 * Acts as a safe no-op for each API already provided natively by the browser's worklet scope.
 */
export async function installWorkletPolyfills(
  audioContext: WorkletCapableAudioContext,
  seed?: readonly [number, number],
): Promise<void> {
  await audioContext.audioWorklet.addModule(buildWorkletPolyfillDataUrl(seed));
}

function writeFourCc(target: Uint8Array, offset: number, bytes: readonly [number, number, number, number]): void {
  target[offset] = bytes[0];
  target[offset + 1] = bytes[1];
  target[offset + 2] = bytes[2];
  target[offset + 3] = bytes[3];
}

interface ValidatedWavLayout {
  readonly sampleRateHz: number;
  readonly channelCount: number;
  readonly frameCount: number;
  readonly dataBytes: number;
  readonly blockAlign: number;
  readonly byteRate: number;
}

function validateWavInputs(
  interleaved: Float32Array,
  sampleRate: number,
  channels: number,
  bytesPerSample: number,
  headerBytes: number,
): ValidatedWavLayout {
  if (!(interleaved instanceof Float32Array)) {
    throw new TypeError('WAV encoder expected a Float32Array of interleaved samples');
  }
  if (
    !Number.isFinite(sampleRate) ||
    !Number.isInteger(sampleRate) ||
    sampleRate < MIN_WAV_SAMPLE_RATE_HZ ||
    sampleRate > MAX_WAV_SAMPLE_RATE_HZ
  ) {
    throw new RangeError(
      `WAV sampleRate must be an integer in ${String(MIN_WAV_SAMPLE_RATE_HZ)}..=${String(MAX_WAV_SAMPLE_RATE_HZ)} Hz, got ${String(sampleRate)}`,
    );
  }
  if (
    !Number.isFinite(channels) ||
    !Number.isInteger(channels) ||
    channels < MIN_WAV_CHANNELS ||
    channels > MAX_WAV_CHANNELS
  ) {
    throw new RangeError(
      `WAV channels must be an integer in ${String(MIN_WAV_CHANNELS)}..=${String(MAX_WAV_CHANNELS)}, got ${String(channels)}`,
    );
  }
  if (interleaved.length % channels !== 0) {
    throw new RangeError(
      `Interleaved buffer length (${String(interleaved.length)}) must be divisible by channels (${String(channels)})`,
    );
  }
  const blockAlign = channels * bytesPerSample;
  const byteRate = sampleRate * blockAlign;
  if (byteRate > MAX_UINT32) {
    throw new RangeError(`WAV byteRate (${String(byteRate)}) exceeds 32-bit RIFF limit`);
  }
  const frameCount = interleaved.length / channels;
  const dataBytes = interleaved.length * bytesPerSample;
  const riffBodyBytes = headerBytes - WAV_RIFF_PREFIX_BYTES + dataBytes;
  if (riffBodyBytes > MAX_UINT32) {
    throw new RangeError(`WAV payload (${String(dataBytes)} bytes) exceeds 32-bit RIFF size limit`);
  }
  return {
    sampleRateHz: sampleRate,
    channelCount: channels,
    frameCount,
    dataBytes,
    blockAlign,
    byteRate,
  };
}

function clampUnitSample(sample: number): number {
  if (Number.isNaN(sample)) {
    return 0;
  }
  if (sample >= 1) {
    return 1;
  }
  if (sample <= -1) {
    return -1;
  }
  return sample;
}

/**
 * Interleaves equal-length planar `left` and `right` `Float32Array` channels into a single
 * stereo `[L0, R0, L1, R1, ...]` `Float32Array`.
 */
export function interleaveStereo(left: Float32Array, right: Float32Array): Float32Array {
  if (left.length !== right.length) {
    throw new RangeError(
      `interleaveStereo expected matching channel lengths, got left=${String(left.length)} and right=${String(right.length)}`,
    );
  }
  const frames = left.length;
  const out = new Float32Array(frames * STEREO_CHANNEL_STRIDE);
  for (let i = 0; i < frames; i += 1) {
    const dst = i * STEREO_CHANNEL_STRIDE;
    out[dst] = left[i] ?? 0;
    out[dst + 1] = right[i] ?? 0;
  }
  return out;
}

/**
 * Encodes interleaved normalized `f32` PCM (`-1.0..=1.0`) into a standard 16-bit signed integer
 * RIFF/WAVE byte array (`WAVE_FORMAT_PCM`).
 *
 * Defaults to stereo (`channels = 2`). Clamps out-of-range and `±Infinity` values to `[-1, +1]`
 * and maps `NaN` to `0`. Throws `RangeError` if `sampleRate`, `channels`, or buffer alignment
 * is invalid.
 */
export function encodeWavPcm16(
  interleaved: Float32Array,
  sampleRate: number,
  channels: number = DEFAULT_WAV_CHANNELS,
): Uint8Array {
  const layout = validateWavInputs(
    interleaved,
    sampleRate,
    channels,
    BYTES_PER_INT16,
    WAV_PCM16_HEADER_BYTES,
  );
  const out = new Uint8Array(WAV_PCM16_HEADER_BYTES + layout.dataBytes);
  const view = new DataView(out.buffer, out.byteOffset, out.byteLength);

  writeFourCc(out, 0, ASCII_RIFF);
  view.setUint32(4, WAV_PCM16_HEADER_BYTES - WAV_RIFF_PREFIX_BYTES + layout.dataBytes, true);
  writeFourCc(out, 8, ASCII_WAVE);
  writeFourCc(out, 12, ASCII_FMT);
  view.setUint32(16, WAV_FMT_CHUNK_BODY_BYTES, true);
  view.setUint16(20, WAV_FORMAT_PCM, true);
  view.setUint16(22, layout.channelCount, true);
  view.setUint32(24, layout.sampleRateHz, true);
  view.setUint32(28, layout.byteRate, true);
  view.setUint16(32, layout.blockAlign, true);
  view.setUint16(34, BITS_PER_PCM16, true);
  writeFourCc(out, 36, ASCII_DATA);
  view.setUint32(40, layout.dataBytes, true);

  let byteOffset = WAV_PCM16_HEADER_BYTES;
  for (let i = 0; i < interleaved.length; i += 1) {
    const clamped = clampUnitSample(interleaved[i] ?? 0);
    const scaled =
      clamped < 0 ? clamped * PCM16_NEGATIVE_MAGNITUDE : clamped * PCM16_MAX_POSITIVE;
    const quantized = Math.max(
      PCM16_MIN_NEGATIVE,
      Math.min(PCM16_MAX_POSITIVE, Math.floor(scaled + 0.5)),
    );
    view.setInt16(byteOffset, quantized, true);
    byteOffset += BYTES_PER_INT16;
  }
  return out;
}

/**
 * Encodes interleaved normalized `f32` PCM (`-1.0..=1.0`) into a 32-bit IEEE float RIFF/WAVE
 * byte array (`WAVE_FORMAT_IEEE_FLOAT`, including the standard `fact` frame-count chunk).
 *
 * Defaults to stereo (`channels = 2`). Clamps out-of-range and `±Infinity` values to `[-1, +1]`
 * and maps `NaN` to `0`. Throws `RangeError` if `sampleRate`, `channels`, or buffer alignment
 * is invalid.
 */
export function encodeWavFloat32(
  interleaved: Float32Array,
  sampleRate: number,
  channels: number = DEFAULT_WAV_CHANNELS,
): Uint8Array {
  const layout = validateWavInputs(
    interleaved,
    sampleRate,
    channels,
    BYTES_PER_FLOAT32,
    WAV_FLOAT32_HEADER_BYTES,
  );
  const out = new Uint8Array(WAV_FLOAT32_HEADER_BYTES + layout.dataBytes);
  const view = new DataView(out.buffer, out.byteOffset, out.byteLength);

  writeFourCc(out, 0, ASCII_RIFF);
  view.setUint32(4, WAV_FLOAT32_HEADER_BYTES - WAV_RIFF_PREFIX_BYTES + layout.dataBytes, true);
  writeFourCc(out, 8, ASCII_WAVE);
  writeFourCc(out, 12, ASCII_FMT);
  view.setUint32(16, WAV_FMT_CHUNK_BODY_BYTES, true);
  view.setUint16(20, WAV_FORMAT_IEEE_FLOAT, true);
  view.setUint16(22, layout.channelCount, true);
  view.setUint32(24, layout.sampleRateHz, true);
  view.setUint32(28, layout.byteRate, true);
  view.setUint16(32, layout.blockAlign, true);
  view.setUint16(34, BITS_PER_FLOAT32, true);
  writeFourCc(out, 36, ASCII_FACT);
  view.setUint32(40, WAV_FACT_CHUNK_BODY_BYTES, true);
  view.setUint32(44, layout.frameCount, true);
  writeFourCc(out, 48, ASCII_DATA);
  view.setUint32(52, layout.dataBytes, true);

  let byteOffset = WAV_FLOAT32_HEADER_BYTES;
  for (let i = 0; i < interleaved.length; i += 1) {
    const clamped = clampUnitSample(interleaved[i] ?? 0);
    view.setFloat32(byteOffset, clamped, true);
    byteOffset += BYTES_PER_FLOAT32;
  }
  return out;
}
