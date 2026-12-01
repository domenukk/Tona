// Full-Duration Real-Shader Browser Audio+Video Exporter (M39.9, M40.4).
// Compiles Tona GLSL ES 3.00 shaders on WebGL2 (with same-context built-in fallback and
// fresh-canvas 2D fallback), encodes offline via WebCodecs (VideoEncoder + AudioEncoder) into
// standards-compliant EBML/Matroska WebM, and falls back to MediaRecorder when unavailable.
(() => {
  type MuxContainerFormat = 'mp4' | 'webm';
  type VideoShaderRenderBackend = 'webgl2_shader' | 'canvas2d_shader_fallback' | 'custom_renderer';

  interface MuxCodecProfile { readonly mimeType: string; readonly extension: MuxContainerFormat; readonly container: MuxContainerFormat; }
  interface WebmPacket { readonly track: 1 | 2; readonly timestampMs: number; readonly isKey: boolean; readonly data: Uint8Array; }
  interface OfflineFinalizeResult { readonly bytes: Uint8Array; readonly mimeType: string; readonly extension: MuxContainerFormat; readonly hasAudioTrack: boolean; }
  interface WebCodecsVideoConfig { readonly codec: string; readonly width: number; readonly height: number; readonly bitrate: number; readonly framerate: number; }
  interface WebCodecsAudioConfig { readonly codec: string; readonly sampleRate: number; readonly numberOfChannels: number; readonly bitrate: number; }
  interface WebCodecsDecoderMeta { readonly decoderConfig?: { readonly description?: ArrayBuffer | ArrayBufferView }; }

  interface FrameAudioFeatures {
    readonly rms: number; readonly peak: number; readonly energy: number;
    readonly bass: number; readonly mid: number; readonly high: number;
    readonly bands: Float32Array; readonly scope: Float32Array;
  }

  interface FrameShaderUniforms {
    readonly timeSec: number; readonly beat: number; readonly energy: number;
    readonly bass: number; readonly mid: number; readonly high: number;
    readonly bloom: number; readonly strobe: number; readonly width: number; readonly height: number;
    readonly sceneIndex: number; readonly themeRgb: readonly [number, number, number];
    readonly kaleidoscope: number; readonly reactivity: number; readonly zoom: number;
    readonly rotation: number; readonly hueShift: number; readonly speed: number;
  }

  interface ScriptVideoDirectives {
    readonly preset?: string; readonly shaderSnippet?: string; readonly bloom?: number;
    readonly kaleidoscope?: number; readonly zoom?: number; readonly hueShift?: number;
    readonly strobe?: number; readonly reactivity?: number; readonly rotation?: number; readonly speed?: number;
  }

  interface MediaRecorderLike {
    state: string; ondataavailable: ((ev: { readonly data: Blob | null }) => void) | null;
    onerror: ((ev: { readonly error?: unknown }) => void) | null; onstop: (() => void) | null;
    start(timeslice?: number): void; stop(): void;
  }
  interface MediaRecorderConstructorLike {
    new (stream: MediaStream, options?: { readonly mimeType?: string; readonly videoBitsPerSecond?: number; readonly audioBitsPerSecond?: number }): MediaRecorderLike;
    isTypeSupported?(mimeType: string): boolean;
  }
  interface AudioContextLike {
    readonly sampleRate: number; createBuffer(channels: number, length: number, sampleRate: number): AudioBuffer;
    createBufferSource(): { buffer: AudioBuffer | null; onended: (() => void) | null; connect(destination: AudioNode): AudioNode; start(when?: number): void; stop(when?: number): void };
    createMediaStreamDestination(): { readonly stream: MediaStream }; close(): Promise<void>;
  }
  interface CaptureCanvasLike {
    width: number; height: number;
    getContext(contextId: 'webgl2', attrs?: WebGLContextAttributes): WebGL2RenderingContext | null;
    getContext(contextId: '2d'): CanvasRenderingContext2D | null;
    captureStream?(frameRate?: number): MediaStream;
  }
  interface OfflineFrameEncoderLike {
    readonly extension: MuxContainerFormat; readonly mimeType: string;
    encodeFrame(canvas: CaptureCanvasLike, idx: number, tsUs: number, durUs: number): void | Promise<void>;
    finalize(left: Float32Array, right: Float32Array, sr: number): Promise<Uint8Array | OfflineFinalizeResult>;
  }
  interface EncodedChunkLike {
    readonly type: 'key' | 'delta'; readonly timestamp: number; readonly duration?: number | null; readonly byteLength: number;
    copyTo(destination: BufferSource): void;
  }
  interface WebCodecsEncoderCtor<TCfg, TInput> {
    new (init: { readonly output: (chunk: EncodedChunkLike, meta?: WebCodecsDecoderMeta) => void; readonly error: (err: unknown) => void }): {
      readonly state: string; readonly encodeQueueSize: number; configure(config: TCfg): void;
      encode(input: TInput, opts?: { readonly keyFrame?: boolean }): void; flush(): Promise<void>; close(): void;
    };
    isConfigSupported?(config: TCfg): Promise<{ readonly supported?: boolean }>;
  }
  interface WebCodecsGlobalScope {
    readonly VideoEncoder?: WebCodecsEncoderCtor<WebCodecsVideoConfig, { close(): void }>;
    readonly VideoFrame?: new (src: unknown, init: { readonly timestamp: number; readonly duration: number }) => { close(): void };
    readonly AudioEncoder?: WebCodecsEncoderCtor<WebCodecsAudioConfig, { close(): void }>;
    readonly AudioData?: new (init: {
      readonly format: 'f32-planar'; readonly sampleRate: number; readonly numberOfFrames: number;
      readonly numberOfChannels: number; readonly timestamp: number; readonly data: Float32Array;
    }) => { close(): void };
  }

  interface MuxAudioVideoOptions {
    readonly width: number; readonly height: number; readonly fps: number;
    readonly durationSeconds: number; readonly startBeat?: number; readonly bpm?: number;
    readonly audioLeft: Float32Array; readonly audioRight: Float32Array; readonly sampleRate: number;
    readonly preset?: string; readonly sourceCode?: string; readonly shaderSource?: string;
    readonly compiledGlslEs300?: string; readonly shaderParams?: readonly number[];
    readonly bloom?: number; readonly strobe?: number; readonly sceneIndex?: number;
    readonly themeRgb?: readonly [number, number, number]; readonly preferredFormat?: MuxContainerFormat;
    readonly videoBitsPerSecond?: number; readonly audioBitsPerSecond?: number;
    readonly renderFrame?: (ctx: CanvasRenderingContext2D, idx: number, t: number, rms: number, peak: number, f: FrameAudioFeatures) => void;
    readonly offlineEncoderFactory?: (cfg: {
      readonly width: number; readonly height: number; readonly fps: number;
      readonly durationSeconds: number; readonly preferredFormat: MuxContainerFormat;
    }) => OfflineFrameEncoderLike | null;
    readonly canvasFactory?: (width: number, height: number) => CaptureCanvasLike;
    readonly audioContextFactory?: (sampleRate: number) => AudioContextLike;
    readonly mediaRecorderCtor?: MediaRecorderConstructorLike;
    readonly mediaStreamCtor?: new (tracks: MediaStreamTrack[]) => MediaStream;
    readonly frameIntervalMs?: number; readonly maxRealtimeFrames?: number;
  }

  interface MuxedAudioVideoResult {
    readonly bytes: Uint8Array; readonly mimeType: string;
    readonly extension: MuxContainerFormat; readonly container: MuxContainerFormat;
    readonly durationSeconds: number; readonly frameCount: number;
    readonly backend: VideoShaderRenderBackend;
    readonly width: number; readonly height: number; readonly fps: number;
    readonly hasAudioTrack: boolean; readonly hasVideoTrack: boolean;
  }

  const MP4_FIRST_PROFILES: readonly MuxCodecProfile[] = [
    { mimeType: 'video/mp4;codecs=avc1.42E01E,mp4a.40.2', extension: 'mp4', container: 'mp4' },
    { mimeType: 'video/mp4;codecs=avc1,mp4a', extension: 'mp4', container: 'mp4' },
    { mimeType: 'video/mp4', extension: 'mp4', container: 'mp4' },
    { mimeType: 'video/webm;codecs=vp9,opus', extension: 'webm', container: 'webm' },
    { mimeType: 'video/webm;codecs=vp8,opus', extension: 'webm', container: 'webm' },
    { mimeType: 'video/webm', extension: 'webm', container: 'webm' },
  ];

  const WEBM_FIRST_PROFILES: readonly MuxCodecProfile[] = [
    { mimeType: 'video/webm;codecs=vp9,opus', extension: 'webm', container: 'webm' },
    { mimeType: 'video/webm;codecs=vp8,opus', extension: 'webm', container: 'webm' },
    { mimeType: 'video/webm', extension: 'webm', container: 'webm' },
    { mimeType: 'video/mp4;codecs=avc1.42E01E,mp4a.40.2', extension: 'mp4', container: 'mp4' },
    { mimeType: 'video/mp4', extension: 'mp4', container: 'mp4' },
  ];

  const MIN_VIDEO_DURATION_SECONDS = 0.05, MAX_VIDEO_DURATION_SECONDS = 7_200.0;
  const DEFAULT_VIDEO_BITRATE_BPS = 4_500_000, DEFAULT_AUDIO_BITRATE_BPS = 192_000;
  const OPUS_SAMPLE_RATE = 48_000, OPUS_FRAME_SAMPLES = 960, OPUS_PRE_SKIP_SAMPLES = 312;
  const MAX_ENCODER_QUEUE_DEPTH = 8, CLUSTER_KEYFRAME_MS = 2_000, CLUSTER_HARD_MAX_MS = 30_000;
  const SPECTRUM_BAND_COUNT = 32, SCOPE_SAMPLE_COUNT = 64, DEFAULT_BPM = 120.0;

  const FULLSCREEN_VERTEX_GLSL = [
    '#version 300 es', 'precision highp float;', 'out vec2 v_uv;', 'void main() {',
    '  vec2 pts[3] = vec2[3](vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0));',
    '  vec2 xy = pts[gl_VertexID]; gl_Position = vec4(xy, 0.0, 1.0); v_uv = xy * 0.5 + 0.5;', '}',
  ].join('\n');

  const FRAGMENT_HEADER_GLSL = [
    '#version 300 es', 'precision highp float;', 'in vec2 v_uv;', 'out vec4 fragColor;',
    'uniform float u_time, u_beat, u_energy, u_bass, u_mid, u_high, u_bloom, u_strobe;',
    'uniform float u_scene_index, u_kaleidoscope, u_zoom, u_hue_shift;',
    'uniform vec2 u_resolution;', 'uniform vec3 u_theme_rgb;',
    'vec4 _tonaToRgba(vec4 c) { return c; }', 'vec4 _tonaToRgba(vec3 c) { return vec4(c, 1.0); }',
    'vec4 _tonaToRgba(vec2 c) { return vec4(c, 0.5, 1.0); }', 'vec4 _tonaToRgba(float c) { return vec4(vec3(c), 1.0); }',
  ].join('\n');

  const clampNum = (v: number, lo: number, hi: number): number =>
    Number.isFinite(v) ? Math.max(lo, Math.min(hi, v)) : lo;

  function resolveFullVideoDurationSeconds(req: number, pcmFrames: number, sr: number): number {
    const pcmSec = pcmFrames > 0 ? pcmFrames / Math.max(1, sr) : 0.0;
    return clampNum(Number.isFinite(req) && req > 0 ? req : pcmSec, MIN_VIDEO_DURATION_SECONDS, MAX_VIDEO_DURATION_SECONDS);
  }

  function negotiateMuxContainerCodec(
    preferredFormat: MuxContainerFormat = 'webm',
    overrideCtor?: MediaRecorderConstructorLike,
  ): MuxCodecProfile {
    const ctor =
      overrideCtor ??
      (typeof MediaRecorder !== 'undefined' ? (MediaRecorder as unknown as MediaRecorderConstructorLike) : undefined);
    if (typeof ctor !== 'function') {
      throw new Error('Browser MediaRecorder API is unavailable for muxed audio+video export. Try animated GIF or WAV/FLAC audio export.');
    }
    const candidates = preferredFormat === 'mp4' ? MP4_FIRST_PROFILES : WEBM_FIRST_PROFILES;
    if (typeof ctor.isTypeSupported === 'function') {
      for (const profile of candidates) {
        if (ctor.isTypeSupported(profile.mimeType)) return { ...profile };
      }
      throw new Error(
        `No supported audio+video MediaRecorder codec available in this browser (probed: ${candidates.map((p) => p.mimeType).join(', ')}).`,
      );
    }
    return { ...candidates[0] };
  }

  function computeWindowAudioFeatures(
    left: Float32Array,
    right: Float32Array,
    startFrame: number,
    windowFrames: number,
  ): FrameAudioFeatures {
    const len = Math.min(left.length, right.length);
    const bands = new Float32Array(SPECTRUM_BAND_COUNT);
    const scope = new Float32Array(SCOPE_SAMPLE_COUNT);
    if (len === 0) return { rms: 0, peak: 0, energy: 0, bass: 0, mid: 0, high: 0, bands, scope };
    const start = Math.max(0, Math.min(startFrame, len - 1));
    const end = Math.min(len, start + Math.max(1, windowFrames));
    const count = Math.max(1, end - start);

    let sumSq = 0, peak = 0, lp = 0, bp = 0, bassSq = 0, midSq = 0, highSq = 0;
    for (let i = start; i < end; i++) {
      const l = left[i], r = right[i], m = 0.5 * (l + r);
      sumSq += m * m;
      const p = Math.max(Math.abs(l), Math.abs(r));
      if (p > peak) peak = p;
      lp += 0.045 * (m - lp);
      bp += 0.22 * (m - lp - bp);
      const hp = m - lp - bp;
      bassSq += lp * lp;
      midSq += bp * bp;
      highSq += hp * hp;
    }
    const rms = clampNum(Math.sqrt(sumSq / count), 0, 1.5);
    const bass = clampNum(Math.sqrt(bassSq / count) * 2.2, 0, 1);
    const mid = clampNum(Math.sqrt(midSq / count) * 2.4, 0, 1);
    const high = clampNum(Math.sqrt(highSq / count) * 2.8, 0, 1);
    const energy = clampNum(Math.max(rms, bass * 0.5 + mid * 0.35 + high * 0.15), 0, 1);
    for (let s = 0; s < SCOPE_SAMPLE_COUNT; s++) {
      const idx = start + Math.floor((s * count) / SCOPE_SAMPLE_COUNT);
      scope[s] = clampNum(0.5 * (left[idx] + right[idx]), -1, 1);
    }
    const stride = Math.min(count, 256);
    for (let b = 0; b < SPECTRUM_BAND_COUNT; b++) {
      const coeff = 2 * Math.cos((0.015 + 0.45 * Math.pow(b / (SPECTRUM_BAND_COUNT - 1), 1.7)) * Math.PI * 2);
      let s1 = 0, s2 = 0;
      for (let k = 0; k < stride; k++) {
        const idx = start + Math.floor((k * count) / stride);
        const s0 = 0.5 * (left[idx] + right[idx]) + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
      }
      bands[b] = clampNum(Math.sqrt(Math.max(0, s1 * s1 + s2 * s2 - coeff * s1 * s2)) / Math.max(1, stride * 0.28), 0, 1);
    }
    return { rms, peak: clampNum(peak, 0, 1.5), energy, bass, mid, high, bands, scope };
  }

  const isWgslShader = (src: string): boolean =>
    src.includes('@fragment') ||
    src.includes('@vertex') ||
    src.includes('@group(') ||
    src.includes('@binding(') ||
    /->\s*@location\s*\(/.test(src) ||
    /\bfn\s+[A-Za-z_][A-Za-z0-9_]*\s*\(/.test(src);

  function buildBuiltinSceneFragmentGlsl(): string {
    return `${FRAGMENT_HEADER_GLSL}
void main() {
  float aspect = u_resolution.x / max(u_resolution.y, 1.0);
  vec2 uv = (v_uv - 0.5) * vec2(aspect, 1.0) * 2.0 / max(u_zoom, 0.25);
  float r = length(uv);
  float ang = atan(uv.y, uv.x);
  if (u_kaleidoscope > 1.05) {
    float seg = 6.2831853 / u_kaleidoscope;
    ang = abs(mod(ang, seg) - 0.5 * seg);
  }
  float ring = abs(sin(r * (5.5 + u_scene_index * 0.9) - u_time * 2.6 - u_bass * 3.8));
  float ray = abs(cos(ang * (3.0 + u_scene_index) + u_beat * 1.4 + u_hue_shift));
  float glow = (0.14 + u_bloom * 0.42) / max(0.06, abs(r - (0.32 + u_energy * 0.42)));
  vec3 col = u_theme_rgb * (0.28 + 0.72 * ring * (0.4 + u_mid))
           + u_theme_rgb.gbr * (ray * (0.25 + u_high * 0.75))
           + u_theme_rgb * clamp(glow, 0.0, 1.6) * 0.35
           + vec3(u_strobe * step(0.5, fract(u_beat * 2.0)) * 0.35);
  fragColor = vec4(clamp(col * clamp(1.18 - 0.32 * r * r, 0.25, 1.0), 0.0, 1.0), 1.0);
}
`;
  }

  function buildFragmentGlslFromOptions(options: MuxAudioVideoOptions): string {
    const compiled = (options.compiledGlslEs300 ?? '').trim();
    if (compiled.length > 0 && !isWgslShader(compiled) && /\bvoid\s+main\s*\(/.test(compiled)) {
      return compiled.startsWith('#version') ? compiled : `${FRAGMENT_HEADER_GLSL}\n${compiled}\n`;
    }
    const inferred = options.shaderSource === undefined ? extractScriptVideoDirectives(options.sourceCode).shaderSnippet : undefined;
    const raw = (options.shaderSource ?? inferred ?? '').trim();
    if (raw.length === 0 || isWgslShader(raw)) return buildBuiltinSceneFragmentGlsl();
    if (/\bvoid\s+main\s*\(/.test(raw)) {
      const clean = raw.replace(/\bgl_FragColor\b/g, 'fragColor');
      return clean.startsWith('#version') ? clean : `${FRAGMENT_HEADER_GLSL}\n${clean}\n`;
    }
    const locals = [
      '  vec2 uv = (v_uv - 0.5) * 2.0 / max(u_zoom, 0.25), p = uv;',
      '  float time = u_time, t = u_time, beat = u_beat, energy = u_energy;',
      '  float bass = u_bass, mid = u_mid, high = u_high, bloom = u_bloom, strobe = u_strobe;',
    ].join('\n');
    if (/\b(fragColor|gl_FragColor)\b/.test(raw)) {
      const body = raw.replace(/\bgl_FragColor\b/g, 'fragColor').trim();
      const stmt = body.endsWith(';') || body.endsWith('}') ? body : `${body};`;
      return `${FRAGMENT_HEADER_GLSL}\nvoid main() {\n${locals}\n  ${stmt}\n}\n`;
    }
    const lambda = /^\s*(?:\([^)]{0,48}\)|[A-Za-z_][A-Za-z0-9_]*)\s*=>\s*([\s\S]+)$/.exec(raw);
    const expr = (lambda ? lambda[1] : raw).trim().replace(/;+\s*$/, '');
    if (expr.length === 0) return buildBuiltinSceneFragmentGlsl();
    const assign = /^vec4\s*\(/.test(expr)
      ? `fragColor = ${expr};`
      : /^vec3\s*\(/.test(expr)
        ? `fragColor = vec4(${expr}, 1.0);`
        : `fragColor = _tonaToRgba(${expr});`;
    return `${FRAGMENT_HEADER_GLSL}\nvoid main() {\n${locals}\n  ${assign}\n}\n`;
  }

  class ShaderFrameRenderer {
    private disposed = false;
    private readonly u1f: Map<string, WebGLUniformLocation | null>;
    private readonly uRes: WebGLUniformLocation | null;
    private readonly uTheme: WebGLUniformLocation | null;
    private readonly vao: WebGLVertexArrayObject | null;
    private readonly buffers: WebGLBuffer[] = [];
    private readonly textures: WebGLTexture[] = [];

    private constructor(
      private readonly gl: WebGL2RenderingContext,
      private readonly program: WebGLProgram,
      private readonly shaders: WebGLShader[],
    ) {
      const u1fNames = [
        'u_time', 'u_beat', 'u_energy', 'u_bass', 'u_mid', 'u_high',
        'u_bloom', 'u_strobe', 'u_scene_index', 'u_kaleidoscope', 'u_zoom', 'u_hue_shift',
      ] as const;
      this.u1f = new Map<string, WebGLUniformLocation | null>(u1fNames.map((n) => [n, gl.getUniformLocation(program, n)]));
      this.uRes = gl.getUniformLocation(program, 'u_resolution');
      this.uTheme = gl.getUniformLocation(program, 'u_theme_rgb');
      this.vao = typeof gl.createVertexArray === 'function' ? gl.createVertexArray() : null;
    }

    static tryCreate(canvas: CaptureCanvasLike, fragmentGlsl: string, fallbackFragmentGlsl: string): ShaderFrameRenderer | null {
      let gl: WebGL2RenderingContext | null = null;
      try { gl = canvas.getContext('webgl2', { alpha: false, antialias: true, preserveDrawingBuffer: true }); } catch { return null; }
      if (!gl || typeof gl.createShader !== 'function') return null;
      const ctx = gl;
      const compile = (stage: number, src: string): WebGLShader | null => {
        const sh = ctx.createShader(stage); if (!sh) return null;
        ctx.shaderSource(sh, src); ctx.compileShader(sh);
        if (ctx.getShaderParameter(sh, ctx.COMPILE_STATUS)) return sh;
        ctx.deleteShader(sh); return null;
      };
      const link = (fragSrc: string): { readonly prog: WebGLProgram; readonly shaders: WebGLShader[] } | null => {
        const vs = compile(ctx.VERTEX_SHADER, FULLSCREEN_VERTEX_GLSL), fs = compile(ctx.FRAGMENT_SHADER, fragSrc);
        const prog = vs && fs ? ctx.createProgram() : null;
        if (vs && fs && prog) {
          ctx.attachShader(prog, vs); ctx.attachShader(prog, fs); ctx.linkProgram(prog);
          if (ctx.getProgramParameter(prog, ctx.LINK_STATUS)) return { prog, shaders: [vs, fs] };
        }
        if (vs) ctx.deleteShader(vs);
        if (fs) ctx.deleteShader(fs);
        if (prog) ctx.deleteProgram(prog);
        return null;
      };
      const linked = link(fragmentGlsl) ?? (fallbackFragmentGlsl !== fragmentGlsl ? link(fallbackFragmentGlsl) : null);
      if (!linked) {
        if (typeof ctx.getExtension === 'function') ctx.getExtension('WEBGL_lose_context')?.loseContext();
        return null;
      }
      return new ShaderFrameRenderer(ctx, linked.prog, linked.shaders);
    }

    render(u: FrameShaderUniforms): void {
      if (this.disposed) return;
      const ctx = this.gl;
      ctx.viewport(0, 0, u.width, u.height);
      ctx.useProgram(this.program);
      if (this.vao) ctx.bindVertexArray(this.vao);
      const pairs: readonly (readonly [string, number])[] = [
        ['u_time', u.timeSec], ['u_beat', u.beat], ['u_energy', u.energy], ['u_bass', u.bass],
        ['u_mid', u.mid], ['u_high', u.high], ['u_bloom', u.bloom], ['u_strobe', u.strobe],
        ['u_scene_index', u.sceneIndex], ['u_kaleidoscope', u.kaleidoscope], ['u_zoom', u.zoom], ['u_hue_shift', u.hueShift],
      ];
      for (const [k, v] of pairs) { const loc = this.u1f.get(k); if (loc) ctx.uniform1f(loc, v); }
      if (this.uRes) ctx.uniform2f(this.uRes, u.width, u.height);
      if (this.uTheme) ctx.uniform3f(this.uTheme, u.themeRgb[0], u.themeRgb[1], u.themeRgb[2]);
      ctx.drawArrays(ctx.TRIANGLES, 0, 3);
      ctx.flush();
    }

    dispose(): void {
      if (this.disposed) return;
      this.disposed = true;
      const ctx = this.gl;
      if (typeof ctx.bindVertexArray === 'function') ctx.bindVertexArray(null);
      if (typeof ctx.useProgram === 'function') ctx.useProgram(null);
      for (const sh of this.shaders) {
        if (typeof ctx.detachShader === 'function') ctx.detachShader(this.program, sh);
        if (typeof ctx.deleteShader === 'function') ctx.deleteShader(sh);
      }
      this.shaders.length = 0;
      for (const buf of this.buffers) { if (typeof ctx.deleteBuffer === 'function') ctx.deleteBuffer(buf); }
      this.buffers.length = 0;
      for (const tex of this.textures) { if (typeof ctx.deleteTexture === 'function') ctx.deleteTexture(tex); }
      this.textures.length = 0;
      if (this.vao && typeof ctx.deleteVertexArray === 'function') ctx.deleteVertexArray(this.vao);
      if (typeof ctx.deleteProgram === 'function') ctx.deleteProgram(this.program);
      if (typeof ctx.getExtension === 'function') ctx.getExtension('WEBGL_lose_context')?.loseContext();
    }
  }

  function createWebGl2ShaderRenderer(
    canvas: CaptureCanvasLike,
    fragmentGlsl: string,
    fallbackFragmentGlsl: string,
  ): ShaderFrameRenderer | null {
    return ShaderFrameRenderer.tryCreate(canvas, fragmentGlsl, fallbackFragmentGlsl);
  }

  const isIdentChar = (ch: string): boolean => {
    const c = ch.charCodeAt(0);
    return (c >= 48 && c <= 57) || (c >= 65 && c <= 90) || (c >= 97 && c <= 122) || c === 95;
  };
  const scanIdentEnd = (src: string, start: number, limit: number): number => {
    let i = start;
    while (i < limit && isIdentChar(src[i])) i++;
    return i;
  };

  function skipWsAndComments(src: string, start: number, limit: number): number {
    let i = start;
    while (i < limit) {
      const c = src.charCodeAt(i);
      if (c === 32 || c === 9 || c === 10 || c === 13) i++;
      else if (c === 47 && i + 1 < limit && src.charCodeAt(i + 1) === 47) {
        i += 2;
        while (i < limit && src.charCodeAt(i) !== 10) i++;
      } else if (c === 47 && i + 1 < limit && src.charCodeAt(i + 1) === 42) {
        i += 2;
        while (i + 1 < limit && !(src.charCodeAt(i) === 42 && src.charCodeAt(i + 1) === 47)) i++;
        i = Math.min(limit, i + 2);
      } else break;
    }
    return i;
  }

  function readQuotedString(src: string, openIdx: number, limit: number): { readonly value: string; readonly next: number } | null {
    const quote = src.charCodeAt(openIdx);
    if (quote !== 34 && quote !== 39) return null;
    let out = '', i = openIdx + 1;
    const escapes: Record<string, string> = { n: '\n', r: '\r', t: '\t' };
    while (i < limit) {
      const code = src.charCodeAt(i);
      if (code === quote) return { value: out, next: i + 1 };
      if (code === 92 && i + 1 < limit) {
        const esc = src[i + 1];
        if ((esc === 'x' && i + 3 < limit) || (esc === 'u' && i + 5 < limit)) {
          const w = esc === 'x' ? 2 : 4;
          const hex = Number.parseInt(src.slice(i + 2, i + 2 + w), 16);
          out += Number.isFinite(hex) ? String.fromCharCode(hex) : esc;
          i += 2 + w;
        } else { out += escapes[esc] ?? esc; i += 2; }
        continue;
      }
      out += src[i++];
    }
    return null;
  }

  function skipBalancedArg(src: string, start: number, limit: number): number {
    let i = start, depth = 0;
    while (i < limit) {
      i = skipWsAndComments(src, i, limit);
      if (i >= limit) break;
      const c = src.charCodeAt(i);
      if (c === 34 || c === 39) { const q = readQuotedString(src, i, limit); i = q ? q.next : limit; continue; }
      if (c === 40 || c === 91 || c === 123) depth++;
      else if (c === 41 || c === 93 || c === 125) { if (depth === 0) break; depth--; }
      else if (c === 44 && depth === 0) break;
      i++;
    }
    return i;
  }

  function extractScriptVideoDirectives(sourceCode: string | undefined): ScriptVideoDirectives {
    if (!sourceCode || sourceCode.trim().length === 0) return {};
    const len = sourceCode.length;
    const stringBindings = new Map<string, string>();
    const nums: Record<string, number> = {};
    let preset: string | undefined;
    let shaderSnippet: string | undefined;

    const acceptShader = (raw: string | undefined): string | undefined => {
      const s = (raw ?? '').trim();
      return s.length > 0 && !isWgslShader(s) ? s : undefined;
    };
    const parseArgs = (argStart: number, argEnd: number): void => {
      let p = argStart;
      while (p < argEnd) {
        p = skipWsAndComments(sourceCode, p, argEnd);
        if (p >= argEnd) break;
        if (sourceCode.charCodeAt(p) === 44) { p++; continue; }
        if (sourceCode.charCodeAt(p) === 35) {
          const sEnd = scanIdentEnd(sourceCode, p + 1, argEnd);
          if (sEnd > p + 1 && preset === undefined) preset = sourceCode.slice(p + 1, sEnd);
          p = skipBalancedArg(sourceCode, sEnd, argEnd);
          continue;
        }
        const kEnd = scanIdentEnd(sourceCode, p, argEnd);
        const colon = skipWsAndComments(sourceCode, kEnd, argEnd);
        if (kEnd === p || colon >= argEnd || sourceCode.charCodeAt(colon) !== 58) {
          p = skipBalancedArg(sourceCode, p, argEnd);
          continue;
        }
        const key = sourceCode.slice(p, kEnd);
        const valPos = skipWsAndComments(sourceCode, colon + 1, argEnd);
        if (valPos >= argEnd) break;
        if (key === 'scene' || key === 'preset') {
          if (sourceCode.charCodeAt(valPos) === 35) {
            const sEnd = scanIdentEnd(sourceCode, valPos + 1, argEnd);
            if (sEnd > valPos + 1) preset = sourceCode.slice(valPos + 1, sEnd);
            p = skipBalancedArg(sourceCode, sEnd, argEnd);
          } else {
            const q = readQuotedString(sourceCode, valPos, argEnd);
            const cleaned = q?.value.trim().replace(/^#/, '') ?? '';
            if (cleaned.length > 0) preset = cleaned;
            p = skipBalancedArg(sourceCode, q ? q.next : valPos, argEnd);
          }
        } else if (key === 'shader' || key === 'fragment_shader' || key === 'glsl') {
          const q = readQuotedString(sourceCode, valPos, argEnd);
          if (q) {
            shaderSnippet = acceptShader(q.value);
            p = skipBalancedArg(sourceCode, q.next, argEnd);
          } else {
            const idEnd = scanIdentEnd(sourceCode, valPos, argEnd);
            const bound = idEnd > valPos ? stringBindings.get(sourceCode.slice(valPos, idEnd)) : undefined;
            if (bound !== undefined) shaderSnippet = acceptShader(bound);
            p = skipBalancedArg(sourceCode, idEnd, argEnd);
          }
        } else {
          const exprEnd = skipBalancedArg(sourceCode, valPos, argEnd);
          const m = /^[+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?/.exec(sourceCode.slice(valPos, exprEnd).trim());
          if (m && Number.isFinite(Number.parseFloat(m[0]))) nums[key] = Number.parseFloat(m[0]);
          p = exprEnd;
        }
      }
    };

    let idx = 0;
    while (idx < len) {
      idx = skipWsAndComments(sourceCode, idx, len);
      if (idx >= len) break;
      const c = sourceCode.charCodeAt(idx);
      if (c === 34 || c === 39) { const q = readQuotedString(sourceCode, idx, len); idx = q ? q.next : len; continue; }
      if (!isIdentChar(sourceCode[idx])) { idx++; continue; }
      const idEnd = scanIdentEnd(sourceCode, idx + 1, len);
      const ident = sourceCode.slice(idx, idEnd);
      if (ident === 'let') {
        const nStart = skipWsAndComments(sourceCode, idEnd, len);
        const nEnd = scanIdentEnd(sourceCode, nStart, len);
        const eq = skipWsAndComments(sourceCode, nEnd, len);
        if (nEnd > nStart && eq < len && sourceCode.charCodeAt(eq) === 61 && sourceCode.charCodeAt(eq + 1) !== 61) {
          const rhs = skipWsAndComments(sourceCode, eq + 1, len);
          const q = rhs < len ? readQuotedString(sourceCode, rhs, len) : null;
          if (q) { stringBindings.set(sourceCode.slice(nStart, nEnd), q.value); idx = q.next; continue; }
        }
      } else if (ident === 'VideoOut') {
        const openPos = skipWsAndComments(sourceCode, idEnd, len);
        if (openPos < len && sourceCode.charCodeAt(openPos) === 40) {
          let scan = openPos + 1, depth = 1;
          while (scan < len && depth > 0) {
            scan = skipWsAndComments(sourceCode, scan, len);
            if (scan >= len) break;
            const sc = sourceCode.charCodeAt(scan);
            if (sc === 34 || sc === 39) { const q = readQuotedString(sourceCode, scan, len); scan = q ? q.next : len; continue; }
            if (sc === 40) depth++; else if (sc === 41) depth--;
            scan++;
          }
          parseArgs(openPos + 1, depth === 0 ? scan - 1 : scan);
          idx = scan;
          continue;
        }
      }
      idx = idEnd;
    }

    return {
      preset, shaderSnippet, bloom: nums.bloom, kaleidoscope: nums.kaleidoscope, zoom: nums.zoom,
      hueShift: nums.hue_shift, strobe: nums.strobe, reactivity: nums.reactivity, rotation: nums.rotation, speed: nums.speed,
    };
  }

  const SCENE_PALETTES: readonly { readonly match: readonly string[]; readonly base: readonly [number, number, number]; readonly sec: readonly [number, number, number]; readonly bg: string }[] = [
    { match: ['acid', 'osc'], base: [0.15, 0.96, 0.42], sec: [0.82, 1.0, 0.25], bg: '#05140A' },
    { match: ['kaleidoscope', 'tunnel'], base: [0.95, 0.22, 0.78], sec: [0.24, 0.85, 1.0], bg: '#0D051F' },
    { match: ['synthwave', 'crt'], base: [1.0, 0.34, 0.56], sec: [0.98, 0.78, 0.22], bg: '#140522' },
    { match: ['minimal', 'grid'], base: [0.78, 0.84, 0.92], sec: [0.32, 0.68, 0.96], bg: '#0F1218' },
    { match: ['halftone'], base: [0.96, 0.52, 0.18], sec: [0.2, 0.92, 0.84], bg: '#0A0A10' },
  ];

  function sceneIndexForPreset(preset: string, explicitIndex?: number): number {
    if (explicitIndex !== undefined && Number.isFinite(explicitIndex)) return explicitIndex;
    const s = preset.trim().replace(/^#/, '').toLowerCase();
    const found = SCENE_PALETTES.findIndex((p) => p.match.some((m) => s.includes(m)));
    return found >= 0 ? found + 1 : 0;
  }

  function hashShaderFingerprint(text: string): number {
    let h = 2166136261 >>> 0;
    for (let i = 0; i < text.length; i++) h = Math.imul((h ^ text.charCodeAt(i)) >>> 0, 16777619) >>> 0;
    return h >>> 0;
  }

  function resolveThemePalette(
    preset: string,
    themeRgb: readonly [number, number, number] | undefined,
    hueShiftRad: number,
  ): { readonly bg: string; readonly pri: string; readonly sec: string; readonly rgb: readonly [number, number, number] } {
    const s = preset.trim().replace(/^#/, '').toLowerCase();
    const hit = SCENE_PALETTES.find((p) => p.match.some((m) => s.includes(m)));
    const base: readonly [number, number, number] = themeRgb
      ? [clampNum(themeRgb[0], 0, 1), clampNum(themeRgb[1], 0, 1), clampNum(themeRgb[2], 0, 1)]
      : (hit?.base ?? [0.0, 0.88, 1.0]);
    const secBase: readonly [number, number, number] = hit?.sec ?? [0.72, 0.28, 1.0];
    const bg = hit?.bg ?? '#080A1C';
    const rotateHue = (c: readonly [number, number, number]): [number, number, number] => {
      if (Math.abs(hueShiftRad) < 1e-4) return [c[0], c[1], c[2]];
      const cs = Math.cos(hueShiftRad), sn = Math.sin(hueShiftRad);
      const y = 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
      const u = c[0] - y, v = c[2] - y;
      const ru = u * cs - v * sn, rv = u * sn + v * cs;
      return [clampNum(y + ru, 0, 1), clampNum(y - 0.509 * ru - 0.194 * rv, 0, 1), clampNum(y + rv, 0, 1)];
    };
    const toCss = (c: readonly [number, number, number]): string =>
      `rgb(${Math.round(c[0] * 255)}, ${Math.round(c[1] * 255)}, ${Math.round(c[2] * 255)})`;
    const pRot = rotateHue(base);
    return { bg, pri: toCss(pRot), sec: toCss(rotateHue(secBase)), rgb: pRot };
  }

  function renderAudioReactiveCanvasFrame(
    ctx: CanvasRenderingContext2D,
    width: number,
    height: number,
    timeSec: number,
    rms: number,
    peak: number,
    preset = 'cyberpunk_spectrum',
    features?: FrameAudioFeatures,
    uniforms?: FrameShaderUniforms,
    shaderSignature = '',
  ): void {
    const sigShift = shaderSignature.length > 0 ? ((hashShaderFingerprint(shaderSignature) & 0xffff) / 65535) * Math.PI * 2 : 0;
    const hueShift = (uniforms?.hueShift ?? 0) + sigShift;
    const palette = resolveThemePalette(preset, uniforms?.themeRgb, hueShift);
    const reactivity = uniforms?.reactivity ?? 1.15;
    const bloom = uniforms?.bloom ?? 0.65;
    const kaleidoscope = uniforms?.kaleidoscope ?? 1.0;
    const zoom = uniforms?.zoom ?? 1.0;

    ctx.fillStyle = palette.bg;
    ctx.fillRect(0, 0, width, height);
    const bands = features?.bands;
    const bandCount = bands ? bands.length : SPECTRUM_BAND_COUNT;
    const barGap = Math.max(1, Math.floor(width / 240));
    const barWidth = Math.max(2, (width - barGap * (bandCount + 1)) / bandCount);
    ctx.fillStyle = palette.pri;
    for (let i = 0; i < bandCount; i++) {
      const mag = bands
        ? clampNum(bands[i] * reactivity, 0, 1)
        : clampNum((rms * 1.6 + peak * 0.4) * (0.3 + 0.7 * Math.abs(Math.sin(timeSec * 3.1 + i * 0.35))), 0, 1);
      const sym = kaleidoscope > 1.05 ? 0.75 + 0.25 * Math.abs(Math.cos((i / bandCount) * kaleidoscope * Math.PI + hueShift)) : 1;
      const barH = Math.max(2, (height * (0.68 + 0.14 * Math.min(1, bloom)) * mag * sym) / Math.max(0.5, Math.min(1.6, zoom)));
      ctx.fillRect(barGap + i * (barWidth + barGap), height - barH, barWidth, barH);
    }
    ctx.strokeStyle = palette.sec;
    ctx.lineWidth = Math.max(1.5, height / 160);
    ctx.beginPath();
    const scope = features?.scope;
    const scopeLen = scope ? scope.length : SCOPE_SAMPLE_COUNT;
    for (let i = 0; i < scopeLen; i++) {
      const x = (i / Math.max(1, scopeLen - 1)) * width;
      const s = scope ? scope[i] : Math.sin((i / scopeLen) * Math.PI * 6 + timeSec * 7.5) * Math.min(0.45, peak);
      const y = height * 0.46 - s * height * (0.34 / Math.max(0.5, zoom));
      if (i === 0) ctx.moveTo(x, y);
      else ctx.lineTo(x, y);
    }
    ctx.stroke();
    if (typeof ctx.arc === 'function') {
      ctx.beginPath();
      ctx.arc(width * 0.5, height * 0.5, Math.max(4, Math.min(width, height) * (0.14 + 0.24 * (features?.bass ?? rms)) * zoom), 0, Math.PI * 2);
      ctx.stroke();
    }
  }

  function concatBytes(parts: readonly Uint8Array[]): Uint8Array {
    let total = 0; for (const p of parts) total += p.byteLength;
    const out = new Uint8Array(total); let offset = 0;
    for (const p of parts) { out.set(p, offset); offset += p.byteLength; }
    return out;
  }
  function encodeEbmlSize(size: number): Uint8Array {
    const n = Math.max(0, Math.floor(size)); let limit = 0x7f;
    for (let width = 1; width <= 8; width++) {
      if (n <= limit - 1) {
        const out = new Uint8Array(width); let rem = n;
        for (let b = width - 1; b >= 0; b--) { out[b] = rem % 256; rem = Math.floor(rem / 256); }
        out[0] |= 1 << (8 - width);
        return out;
      }
      limit = width < 7 ? limit * 128 + 0x7f : Number.MAX_SAFE_INTEGER;
    }
    throw new Error(`EBML element size exceeds 53-bit limit: ${size}`);
  }
  const ebmlEl = (id: readonly number[], body: Uint8Array): Uint8Array => concatBytes([Uint8Array.from(id), encodeEbmlSize(body.byteLength), body]);
  const ebmlGroup = (id: readonly number[], children: readonly Uint8Array[]): Uint8Array => ebmlEl(id, concatBytes(children));
  function ebmlUint(id: readonly number[], value: number): Uint8Array {
    let rem = Math.max(0, Math.round(value)); const bytes: number[] = [];
    do { bytes.unshift(rem % 256); rem = Math.floor(rem / 256); } while (rem > 0);
    return ebmlEl(id, Uint8Array.from(bytes));
  }
  const ebmlFloat64 = (id: readonly number[], value: number): Uint8Array => {
    const buf = new ArrayBuffer(8); new DataView(buf).setFloat64(0, value, false); return ebmlEl(id, new Uint8Array(buf));
  };
  const ebmlAscii = (id: readonly number[], text: string): Uint8Array => ebmlEl(id, Uint8Array.from(text, (ch) => ch.charCodeAt(0) & 0x7f));
  const buildOpusHead = (inputSr: number): Uint8Array => {
    const head = new Uint8Array(19); head.set(Uint8Array.from('OpusHead', (c) => c.charCodeAt(0)), 0);
    head[8] = 1; head[9] = 2;
    const dv = new DataView(head.buffer); dv.setUint16(10, OPUS_PRE_SKIP_SAMPLES, true); dv.setUint32(12, Math.max(8000, Math.round(inputSr)), true);
    return head;
  };
  function muxWebmContainer(params: {
    readonly width: number; readonly height: number; readonly fps: number; readonly durationSeconds: number;
    readonly videoCodecId: 'V_VP9' | 'V_VP8'; readonly hasAudio: boolean; readonly audioCodecPrivate: Uint8Array;
    readonly audioSampleRate: number; readonly packets: readonly WebmPacket[];
  }): Uint8Array {
    const ebmlHeader = ebmlGroup([0x1a, 0x45, 0xdf, 0xa3], [
      ebmlUint([0x42, 0x86], 1), ebmlUint([0x42, 0xf7], 1), ebmlUint([0x42, 0xf2], 4),
      ebmlUint([0x42, 0xf3], 8), ebmlAscii([0x42, 0x82], 'webm'),
      ebmlUint([0x42, 0x87], 4), ebmlUint([0x42, 0x85], 2),
    ]);
    const segInfo = ebmlGroup([0x15, 0x49, 0xa9, 0x66], [
      ebmlUint([0x2a, 0xd7, 0xb1], 1_000_000),
      ebmlFloat64([0x44, 0x89], Math.max(1.0, params.durationSeconds * 1000.0)),
      ebmlAscii([0x4d, 0x80], 'TonaWebVideoMuxer'),
      ebmlAscii([0x57, 0x41], 'TonaStudio'),
    ]);
    const tracks: Uint8Array[] = [
      ebmlGroup([0xae], [
        ebmlUint([0xd7], 1), ebmlUint([0x73, 0xc5], 1), ebmlUint([0x83], 1),
        ebmlAscii([0x86], params.videoCodecId),
        ebmlUint([0x23, 0xe3, 0x83], Math.max(1, Math.round(1_000_000_000 / params.fps))),
        ebmlGroup([0xe0], [ebmlUint([0xb0], params.width), ebmlUint([0xba], params.height)]),
      ]),
    ];
    if (params.hasAudio) {
      tracks.push(ebmlGroup([0xae], [
        ebmlUint([0xd7], 2), ebmlUint([0x73, 0xc5], 2), ebmlUint([0x83], 2),
        ebmlAscii([0x86], 'A_OPUS'), ebmlEl([0x63, 0xa2], params.audioCodecPrivate),
        ebmlUint([0x56, 0xaa], 6_500_000), ebmlUint([0x56, 0xbb], 80_000_000),
        ebmlGroup([0xe1], [ebmlFloat64([0xb5], params.audioSampleRate), ebmlUint([0x9f], 2)]),
      ]));
    }
    const ordered = [...params.packets].sort((a, b) => a.timestampMs - b.timestampMs || a.track - b.track);
    const clusters: Uint8Array[] = [];
    let clusterStartMs = 0;
    let blocks: Uint8Array[] = [];
    const flushCluster = (): void => {
      if (blocks.length === 0) return;
      clusters.push(ebmlGroup([0x1f, 0x43, 0xb6, 0x75], [ebmlUint([0xe7], clusterStartMs), ...blocks]));
      blocks = [];
    };
    for (const pkt of ordered) {
      const rel = pkt.timestampMs - clusterStartMs;
      if (blocks.length === 0 || rel > CLUSTER_HARD_MAX_MS || rel < 0 || (pkt.track === 1 && pkt.isKey && rel >= CLUSTER_KEYFRAME_MS)) {
        flushCluster();
        clusterStartMs = Math.max(0, pkt.timestampMs);
      }
      const relMs = Math.max(0, Math.min(32767, pkt.timestampMs - clusterStartMs));
      const block = new Uint8Array(4 + pkt.data.byteLength);
      block[0] = 0x80 | pkt.track;
      block[1] = (relMs >> 8) & 0xff;
      block[2] = relMs & 0xff;
      block[3] = pkt.isKey ? 0x80 : 0x00;
      block.set(pkt.data, 4);
      blocks.push(ebmlEl([0xa3], block));
    }
    flushCluster();
    return concatBytes([
      ebmlHeader,
      ebmlGroup([0x18, 0x53, 0x80, 0x67], [segInfo, ebmlGroup([0x16, 0x54, 0xae, 0x6b], tracks), ...clusters]),
    ]);
  }

  function resampleLinear(src: Float32Array, srcSr: number, dstSr: number): Float32Array {
    if (srcSr === dstSr || src.length === 0) return src;
    const dst = new Float32Array(Math.max(1, Math.round((src.length * dstSr) / srcSr)));
    const ratio = srcSr / dstSr;
    const last = src.length - 1;
    for (let i = 0; i < dst.length; i++) {
      const pos = i * ratio;
      const i0 = Math.min(last, Math.floor(pos));
      dst[i] = src[i0] + (src[Math.min(last, i0 + 1)] - src[i0]) * (pos - i0);
    }
    return dst;
  }

  async function encodeOptionalOpusTrack(
    scope: WebCodecsGlobalScope,
    audioLeft: Float32Array,
    audioRight: Float32Array,
    sampleRate: number,
    bitrate: number,
    packets: WebmPacket[],
  ): Promise<{ readonly hasAudio: boolean; readonly codecPrivate: Uint8Array }> {
    let codecPrivate = buildOpusHead(sampleRate);
    const AudioEncoderCtor = scope.AudioEncoder;
    const AudioDataCtor = scope.AudioData;
    if (typeof AudioEncoderCtor !== 'function' || typeof AudioDataCtor !== 'function') {
      return { hasAudio: false, codecPrivate };
    }
    const audioCfg: WebCodecsAudioConfig = { codec: 'opus', sampleRate: OPUS_SAMPLE_RATE, numberOfChannels: 2, bitrate };
    if (typeof AudioEncoderCtor.isConfigSupported === 'function') {
      try {
        if (!(await AudioEncoderCtor.isConfigSupported(audioCfg))?.supported) return { hasAudio: false, codecPrivate };
      } catch (probeErr) {
        console.debug('[TonaWebVideoMuxer] AudioEncoder probe skipped:', probeErr);
        return { hasAudio: false, codecPrivate };
      }
    }
    let audioErr: unknown = null;
    let audioCount = 0;
    const encoder = new AudioEncoderCtor({
      output: (chunk, meta) => {
        const desc = meta?.decoderConfig?.description;
        if (desc) {
          codecPrivate = ArrayBuffer.isView(desc)
            ? new Uint8Array(desc.buffer, desc.byteOffset, desc.byteLength).slice()
            : new Uint8Array(desc).slice();
        }
        if (chunk.byteLength <= 0) return;
        const data = new Uint8Array(chunk.byteLength);
        chunk.copyTo(data);
        audioCount += 1;
        packets.push({ track: 2, timestampMs: Math.max(0, Math.round(chunk.timestamp / 1000)), isKey: true, data });
      },
      error: (err) => { audioErr = err; },
    });
    try {
      encoder.configure(audioCfg);
      const l48 = resampleLinear(audioLeft, sampleRate, OPUS_SAMPLE_RATE);
      const r48 = resampleLinear(audioRight, sampleRate, OPUS_SAMPLE_RATE);
      const total = Math.min(l48.length, r48.length);
      for (let off = 0; off < total && audioErr === null; off += OPUS_FRAME_SAMPLES) {
        const n = Math.min(OPUS_FRAME_SAMPLES, total - off);
        if (encoder.encodeQueueSize > MAX_ENCODER_QUEUE_DEPTH * 2) await encoder.flush();
        const planar = new Float32Array(n * 2);
        planar.set(l48.subarray(off, off + n), 0);
        planar.set(r48.subarray(off, off + n), n);
        const ad = new AudioDataCtor({
          format: 'f32-planar', sampleRate: OPUS_SAMPLE_RATE, numberOfFrames: n,
          numberOfChannels: 2, timestamp: Math.round((off * 1_000_000) / OPUS_SAMPLE_RATE), data: planar,
        });
        try { encoder.encode(ad); } finally { ad.close(); }
      }
      await encoder.flush();
      return { hasAudio: audioErr === null && audioCount > 0, codecPrivate };
    } catch (err) {
      console.warn('[TonaWebVideoMuxer] Opus AudioEncoder skipped:', err);
      return { hasAudio: false, codecPrivate };
    } finally {
      if (encoder.state !== 'closed') encoder.close();
    }
  }

  async function createBuiltinWebCodecsWebmEncoder(config: {
    readonly width: number;
    readonly height: number;
    readonly fps: number;
    readonly durationSeconds: number;
    readonly videoBitsPerSecond: number;
    readonly audioBitsPerSecond: number;
  }): Promise<OfflineFrameEncoderLike | null> {
    const scope = globalThis as unknown as WebCodecsGlobalScope;
    const VideoEncoderCtor = scope.VideoEncoder;
    const VideoFrameCtor = scope.VideoFrame;
    if (typeof VideoEncoderCtor !== 'function' || typeof VideoFrameCtor !== 'function') return null;

    const candidates = [
      { codec: 'vp09.00.10.08', webmId: 'V_VP9' as const, label: 'vp9' as const },
      { codec: 'vp8', webmId: 'V_VP8' as const, label: 'vp8' as const },
    ];
    let chosen: (typeof candidates)[number] | null = null;
    for (const cand of candidates) {
      const cfg: WebCodecsVideoConfig = {
        codec: cand.codec, width: config.width, height: config.height,
        bitrate: config.videoBitsPerSecond, framerate: config.fps,
      };
      if (typeof VideoEncoderCtor.isConfigSupported !== 'function') { chosen = cand; break; }
      try {
        if ((await VideoEncoderCtor.isConfigSupported(cfg))?.supported) { chosen = cand; break; }
      } catch (probeErr) {
        console.debug('[TonaWebVideoMuxer] VideoEncoder probe skipped:', probeErr);
      }
    }
    if (!chosen) return null;

    const packets: WebmPacket[] = [];
    let encoderError: unknown = null;
    const videoEncoder = new VideoEncoderCtor({
      output: (chunk) => {
        if (chunk.byteLength <= 0) return;
        const data = new Uint8Array(chunk.byteLength);
        chunk.copyTo(data);
        packets.push({ track: 1, timestampMs: Math.max(0, Math.round(chunk.timestamp / 1000)), isKey: chunk.type === 'key', data });
      },
      error: (err) => { encoderError = err; },
    });
    try {
      videoEncoder.configure({
        codec: chosen.codec, width: config.width, height: config.height,
        bitrate: config.videoBitsPerSecond, framerate: config.fps,
      });
    } catch (cfgErr) {
      console.debug('[TonaWebVideoMuxer] VideoEncoder configure fallback:', cfgErr);
      if (videoEncoder.state !== 'closed') videoEncoder.close();
      return null;
    }

    const selected = chosen;
    const keyInterval = Math.max(1, config.fps * 2);
    return {
      extension: 'webm',
      mimeType: `video/webm;codecs=${selected.label}`,
      async encodeFrame(canvas, frameIndex, timestampUs, durationUs): Promise<void> {
        if (encoderError !== null) throw encoderError instanceof Error ? encoderError : new Error(String(encoderError));
        if (videoEncoder.encodeQueueSize > MAX_ENCODER_QUEUE_DEPTH) await videoEncoder.flush();
        const vf = new VideoFrameCtor(canvas, { timestamp: timestampUs, duration: durationUs });
        try { videoEncoder.encode(vf, { keyFrame: frameIndex % keyInterval === 0 }); } finally { vf.close(); }
      },
      async finalize(audioLeft, audioRight, sampleRate): Promise<OfflineFinalizeResult> {
        try { await videoEncoder.flush(); } finally { if (videoEncoder.state !== 'closed') videoEncoder.close(); }
        if (encoderError !== null) throw encoderError instanceof Error ? encoderError : new Error(String(encoderError));
        const audio = await encodeOptionalOpusTrack(scope, audioLeft, audioRight, sampleRate, config.audioBitsPerSecond, packets);
        return {
          bytes: muxWebmContainer({
            width: config.width, height: config.height, fps: config.fps, durationSeconds: config.durationSeconds,
            videoCodecId: selected.webmId, hasAudio: audio.hasAudio, audioCodecPrivate: audio.codecPrivate,
            audioSampleRate: OPUS_SAMPLE_RATE, packets,
          }),
          mimeType: audio.hasAudio ? `video/webm;codecs=${selected.label},opus` : `video/webm;codecs=${selected.label}`,
          extension: 'webm',
          hasAudioTrack: audio.hasAudio,
        };
      },
    };
  }

  function createSurfaceCanvas(w: number, h: number, factory?: (cw: number, ch: number) => CaptureCanvasLike): CaptureCanvasLike {
    if (factory) return factory(w, h);
    if (typeof document !== 'undefined' && typeof document.createElement === 'function') {
      const el = document.createElement('canvas');
      el.width = w;
      el.height = h;
      return el as unknown as CaptureCanvasLike;
    }
    if (typeof OffscreenCanvas === 'function') return new OffscreenCanvas(w, h) as unknown as CaptureCanvasLike;
    throw new Error('DOM/Offscreen canvas is unavailable for browser video muxing');
  }

  async function renderAndMuxWebVideo(options: MuxAudioVideoOptions): Promise<MuxedAudioVideoResult> {
    const width = Math.max(16, Math.min(3840, Math.round(options.width))) & ~1;
    const height = Math.max(16, Math.min(2160, Math.round(options.height))) & ~1;
    const fps = Math.max(1, Math.min(120, Math.round(options.fps)));
    const sampleRate = Math.max(8000, Math.min(192000, Math.round(options.sampleRate)));
    const frames = Math.min(options.audioLeft.length, options.audioRight.length);
    if (frames === 0) throw new Error('Cannot mux audio+video with empty PCM audio buffer');

    const durationSeconds = resolveFullVideoDurationSeconds(options.durationSeconds, frames, sampleRate);
    const totalVideoFrames = Math.max(1, Math.round(durationSeconds * fps));
    const samplesPerFrame = Math.max(1, Math.floor(frames / totalVideoFrames));
    const safeBpm = options.bpm && options.bpm > 1.0 ? options.bpm : DEFAULT_BPM;
    const startBeat = options.startBeat !== undefined && Number.isFinite(options.startBeat) && options.startBeat > 0 ? options.startBeat : 0.0;
    const startTimeSec = startBeat * (60.0 / safeBpm);
    const preferredFormat: MuxContainerFormat = options.preferredFormat ?? 'webm';

    const scriptDir = extractScriptVideoDirectives(options.sourceCode);
    const explicitPreset = options.preset && options.preset.trim().length > 0 ? options.preset.trim() : undefined;
    const effectivePreset = explicitPreset ?? scriptDir.preset ?? 'cyberpunk_spectrum';
    const effectiveShaderSrc = options.shaderSource ?? scriptDir.shaderSnippet ?? '';
    const sp = options.shaderParams ?? [];
    const bloom = clampNum(options.bloom ?? scriptDir.bloom ?? sp[0] ?? 0.72, 0, 2);
    const kaleidoscope = clampNum(scriptDir.kaleidoscope ?? sp[1] ?? 1.0, 1, 8);
    const reactivity = clampNum(scriptDir.reactivity ?? sp[2] ?? 1.15, 0.1, 3);
    const zoom = clampNum(scriptDir.zoom ?? sp[4] ?? 1.0, 0.25, 4);
    const rotation = scriptDir.rotation ?? sp[5] ?? 0.0;
    const hueShift = scriptDir.hueShift ?? sp[9] ?? 0.0;
    const speed = clampNum(scriptDir.speed ?? sp[13] ?? 1.0, 0.1, 4);
    const strobe = clampNum(options.strobe ?? scriptDir.strobe ?? sp[15] ?? 0.0, 0, 1);
    const sceneIndex = sceneIndexForPreset(effectivePreset, options.sceneIndex);
    const resolvedTheme = resolveThemePalette(effectivePreset, options.themeRgb, hueShift);

    const builtinGlsl = buildBuiltinSceneFragmentGlsl();
    const fragmentGlsl = buildFragmentGlslFromOptions({ ...options, preset: effectivePreset, shaderSource: effectiveShaderSrc });

    let renderer: ShaderFrameRenderer | null = null;
    try {
      let activeCanvas: CaptureCanvasLike;
      let ctx2d: CanvasRenderingContext2D | null = null;
      let backend: VideoShaderRenderBackend;

      if (options.renderFrame) {
        activeCanvas = createSurfaceCanvas(width, height, options.canvasFactory);
        ctx2d = activeCanvas.getContext('2d');
        backend = 'custom_renderer';
      } else {
        const glCanvas = createSurfaceCanvas(width, height, options.canvasFactory);
        renderer = createWebGl2ShaderRenderer(glCanvas, fragmentGlsl, builtinGlsl);
        if (renderer) {
          activeCanvas = glCanvas;
          backend = 'webgl2_shader';
        } else {
          activeCanvas = createSurfaceCanvas(width, height, options.canvasFactory);
          ctx2d = activeCanvas.getContext('2d');
          backend = 'canvas2d_shader_fallback';
        }
      }
      if (!renderer && !ctx2d) throw new Error('Failed to acquire WebGL2 or 2D canvas context for video muxing');

      const drawFrameAt = (idx: number): void => {
        const localSec = idx / fps, timeSec = startTimeSec + localSec, beat = startBeat + localSec * (safeBpm / 60.0);
        const startSample = Math.min(Math.max(0, frames - 1), Math.floor((idx * frames) / totalVideoFrames));
        const features = computeWindowAudioFeatures(options.audioLeft, options.audioRight, startSample, samplesPerFrame);
        const uniforms: FrameShaderUniforms = {
          timeSec, beat, energy: features.energy, bass: features.bass, mid: features.mid, high: features.high,
          bloom, strobe, width, height, sceneIndex, themeRgb: resolvedTheme.rgb,
          kaleidoscope, reactivity, zoom, rotation, hueShift, speed,
        };
        if (options.renderFrame && ctx2d) {
          options.renderFrame(ctx2d, idx, timeSec, features.rms, features.peak, features);
        } else if (renderer) {
          renderer.render(uniforms);
        } else if (ctx2d) {
          renderAudioReactiveCanvasFrame(
            ctx2d, width, height, timeSec, features.rms, features.peak,
            effectivePreset, features, uniforms, options.compiledGlslEs300 ?? effectiveShaderSrc,
          );
        }
      };

      const videoBitrate = options.videoBitsPerSecond ?? DEFAULT_VIDEO_BITRATE_BPS;
      const audioBitrate = options.audioBitsPerSecond ?? DEFAULT_AUDIO_BITRATE_BPS;
      const offlineEncoder = options.offlineEncoderFactory
        ? options.offlineEncoderFactory({ width, height, fps, durationSeconds, preferredFormat })
        : options.mediaRecorderCtor
          ? null
          : await createBuiltinWebCodecsWebmEncoder({
              width, height, fps, durationSeconds, videoBitsPerSecond: videoBitrate, audioBitsPerSecond: audioBitrate,
            });

      if (offlineEncoder) {
        const frameDurationUs = Math.max(1, Math.round(1_000_000 / fps));
        for (let i = 0; i < totalVideoFrames; i++) {
          drawFrameAt(i);
          await offlineEncoder.encodeFrame(activeCanvas, i, i * frameDurationUs, frameDurationUs);
        }
        const fin = await offlineEncoder.finalize(options.audioLeft.subarray(0, frames), options.audioRight.subarray(0, frames), sampleRate);
        const res: OfflineFinalizeResult = fin instanceof Uint8Array
          ? { bytes: fin, mimeType: offlineEncoder.mimeType, extension: offlineEncoder.extension, hasAudioTrack: true }
          : fin;
        if (res.bytes.byteLength === 0) throw new Error(`Offline video encoder produced 0 bytes for ${res.mimeType}`);
        return {
          bytes: res.bytes, mimeType: res.mimeType, extension: res.extension, container: res.extension,
          durationSeconds, frameCount: totalVideoFrames, backend, width, height, fps,
          hasAudioTrack: res.hasAudioTrack, hasVideoTrack: true,
        };
      }

      if (typeof activeCanvas.captureStream !== 'function') {
        throw new Error('HTMLCanvasElement.captureStream() is unsupported in this browser');
      }
      const negotiated = negotiateMuxContainerCodec(preferredFormat, options.mediaRecorderCtor);
      const RecorderCtor = options.mediaRecorderCtor ?? (MediaRecorder as unknown as MediaRecorderConstructorLike);
      const audioCtx: AudioContextLike = options.audioContextFactory
        ? options.audioContextFactory(sampleRate)
        : (() => {
            const scope = globalThis as typeof globalThis & { webkitAudioContext?: typeof AudioContext };
            const CtxCtor = typeof AudioContext !== 'undefined' ? AudioContext : scope.webkitAudioContext;
            if (typeof CtxCtor !== 'function') throw new Error('Web AudioContext is unavailable for muxed audio+video export');
            return new CtxCtor({ sampleRate }) as unknown as AudioContextLike;
          })();

      const videoStream = activeCanvas.captureStream(fps);
      const audioBuffer = audioCtx.createBuffer(2, frames, sampleRate);
      audioBuffer.getChannelData(0).set(options.audioLeft.subarray(0, frames));
      audioBuffer.getChannelData(1).set(options.audioRight.subarray(0, frames));
      const sourceNode = audioCtx.createBufferSource();
      sourceNode.buffer = audioBuffer;
      const audioDest = audioCtx.createMediaStreamDestination();
      sourceNode.connect(audioDest as unknown as AudioNode);

      const videoTracks = videoStream.getVideoTracks();
      const audioTracks = audioDest.stream.getAudioTracks();
      if (videoTracks.length === 0 || audioTracks.length === 0) {
        throw new Error(`Muxed stream missing required media tracks (video=${videoTracks.length}, audio=${audioTracks.length})`);
      }

      const StreamCtor = options.mediaStreamCtor ?? MediaStream;
      const recorder = new RecorderCtor(new StreamCtor([...videoTracks, ...audioTracks]), {
        mimeType: negotiated.mimeType, videoBitsPerSecond: videoBitrate, audioBitsPerSecond: audioBitrate,
      });
      const chunks: Blob[] = [];
      const targetFrameCap = options.maxRealtimeFrames ? Math.max(1, Math.min(totalVideoFrames, options.maxRealtimeFrames)) : totalVideoFrames;
      let renderedCount = 0;

      try {
        const blob = await new Promise<Blob>((resolve, reject) => {
          let frameIndex = 0, stopped = false;
          let frameTimer: ReturnType<typeof setInterval> | null = null;
          const finishRecording = (): void => {
            if (stopped) return;
            stopped = true;
            if (frameTimer !== null) { clearInterval(frameTimer); frameTimer = null; }
            try { if (recorder.state !== 'inactive') recorder.stop(); } catch (stopErr) { reject(stopErr); }
          };
          recorder.ondataavailable = (ev) => { if (ev.data && ev.data.size > 0) chunks.push(ev.data); };
          recorder.onerror = (ev) => {
            if (frameTimer !== null) { clearInterval(frameTimer); frameTimer = null; }
            reject(new Error(`MediaRecorder error during muxing: ${String(ev.error ?? 'unknown')}`));
          };
          recorder.onstop = () => resolve(new Blob(chunks, { type: negotiated.mimeType }));
          drawFrameAt(0);
          renderedCount = 1;
          frameIndex = 1;
          recorder.start(100);
          sourceNode.onended = finishRecording;
          sourceNode.start(0);
          frameTimer = setInterval(() => {
            if (frameIndex >= targetFrameCap) { finishRecording(); return; }
            drawFrameAt(frameIndex);
            renderedCount += 1;
            frameIndex += 1;
          }, options.frameIntervalMs ?? Math.max(1, Math.round(1000 / fps)));
        });
        const bytes = new Uint8Array(await blob.arrayBuffer());
        if (bytes.byteLength === 0) throw new Error(`MediaRecorder produced 0 bytes for ${negotiated.mimeType}`);
        return {
          bytes, mimeType: negotiated.mimeType, extension: negotiated.extension, container: negotiated.container,
          durationSeconds, frameCount: renderedCount, backend, width, height, fps,
          hasAudioTrack: audioTracks.length > 0, hasVideoTrack: videoTracks.length > 0,
        };
      } finally {
        for (const track of videoTracks) track.stop();
        for (const track of audioTracks) track.stop();
        try { await audioCtx.close(); } catch (closeErr) { console.debug('[TonaWebVideoMuxer] AudioContext close notice:', closeErr); }
      }
    } finally {
      renderer?.dispose();
    }
  }
  const muxAudioAndCanvasToVideo = renderAndMuxWebVideo;

  const muxerApi = {
    ShaderFrameRenderer, resolveFullVideoDurationSeconds, negotiateMuxContainerCodec, computeWindowAudioFeatures,
    extractScriptVideoDirectives, buildFragmentGlslFromOptions, renderAudioReactiveCanvasFrame,
    muxWebmContainer, muxAudioAndCanvasToVideo, renderAndMuxWebVideo,
  } as const;
  (globalThis as typeof globalThis & { TonaWebVideoMuxer?: typeof muxerApi }).TonaWebVideoMuxer = muxerApi;
})();
