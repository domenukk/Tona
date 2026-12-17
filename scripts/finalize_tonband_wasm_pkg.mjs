#!/usr/bin/env node
// Generates dual Node.js + Browser ESM entrypoints, the `tonband/worklet`
// helper submodule, DOM-free Node TypeScript declarations, dual MIT/Apache-2.0
// license files, README, and package.json inside examples/web_embedding/pkg/,
// and verifies 100% export parity against wasm-bindgen's tonband_wasm.js.

import { execFileSync } from "node:child_process";
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { brotliCompressSync, constants as zlibConstants, gzipSync } from "node:zlib";

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(SCRIPT_DIR, "..");
const PKG_DIR = path.join(REPO_ROOT, "examples", "web_embedding", "pkg");
const DAW_PKG_DIR = path.join(REPO_ROOT, "tona", "web", "pkg");
const DAW_BUILD_PKG_DIR = path.join(
  REPO_ROOT,
  "tona",
  "build",
  "web",
  "pkg",
);
const CRATE_CARGO_TOML = path.join(
  REPO_ROOT,
  "crates",
  "tonband-wasm",
  "Cargo.toml",
);
const SDK_TSCONFIG_PATH = path.join(REPO_ROOT, "tsconfig.sdk.json");
const SDK_STAGING_DIR = path.join(REPO_ROOT, "target", "tonband_sdk_build");

const REPOSITORY_TYPE = "git";
const REPOSITORY_URL = "git+https://github.com/domenukk/tona.git";
const REPOSITORY_DIRECTORY = "crates/tonband-wasm";
const HOMEPAGE_URL = "https://github.com/domenukk/tona#readme";
const BUGS_URL = "https://github.com/domenukk/tona/issues";
const MIN_NODE_ENGINE = ">=20.0.0";
const SAMPLE_RATE_PROBE_HZ = 48_000;
const PROBE_QUANTUM_FRAMES = 128;
const GZIP_MAX_LEVEL = 9;
const BROTLI_QUALITY = 9;
const ENV_SKIP_WASM_GZIP = "TONA_SKIP_WASM_GZIP";

function writeCompressedSidecars(targetPath, bytes) {
  if (process.env[ENV_SKIP_WASM_GZIP] === "1") {
    return;
  }
  writeFileSync(`${targetPath}.gz`, gzipSync(bytes, { level: GZIP_MAX_LEVEL }));
  writeFileSync(
    `${targetPath}.br`,
    brotliCompressSync(bytes, {
      params: { [zlibConstants.BROTLI_PARAM_QUALITY]: BROTLI_QUALITY },
    }),
  );
}

const WEB_JS_FILENAME = "tonband_wasm.js";
const WEB_DTS_FILENAME = "tonband_wasm.d.ts";
const WASM_BIN_FILENAME = "tonband_wasm_bg.wasm";
const WASM_DTS_FILENAME = "tonband_wasm_bg.wasm.d.ts";
const NODE_MJS_FILENAME = "tonband_wasm.node.mjs";
const NODE_DMTS_FILENAME = "tonband_wasm.node.d.mts";
const WORKLET_MJS_FILENAME = "worklet.mjs";
const WORKLET_DMTS_FILENAME = "worklet.d.mts";
const README_FILENAME = "README.md";
const LICENSE_MIT_FILENAME = "LICENSE-MIT";
const LICENSE_APACHE_FILENAME = "LICENSE-APACHE";
const PACKAGE_JSON_FILENAME = "package.json";

const PACKAGE_KEYWORDS = [
  "audio",
  "webassembly",
  "wasm",
  "synthesizer",
  "modular-synth",
  "dsp",
  "audioworklet",
  "webaudio",
  "music",
  "game-audio",
  "adaptive-music",
  "live-coding",
  "tona",
  "wav",
  "flac",
];

const REQUIRED_WASM_EXPORTS = [
  "WasmAudioEngine",
  "WasmAudioRuntime",
  "WasmModularGraph",
  "compute_peaks_csv_wasm",
  "default",
  "encode_flac",
  "encode_pcm_to_flac_wasm",
  "encode_pcm_to_wav16_wasm",
  "format_tona_script_fix_wasm",
  "format_tona_script_wasm",
  "get_tona_script_completions_json",
  "initSync",
  "list_available_modules_json",
  "module_descriptor_json",
  "render_tona_script_offline_flac_wasm",
  "render_tona_script_offline_wav16_wasm",
  "scrub_tona_value_in_source_wasm",
  "validate_tona_script_json",
  "wasm_linear_memory",
];

const REQUIRED_WORKLET_EXPORTS = [
  "BINARY_TELEMETRY_F32_LEN",
  "PlanarRenderView",
  "buildWorkletPolyfillDataUrl",
  "encodeWavFloat32",
  "encodeWavPcm16",
  "installWorkletPolyfills",
  "interleaveStereo",
];

const FORBIDDEN_DOM_TOKENS_IN_NODE_DTS = [
  /\bRequestInfo\b/,
  /\bResponse\b/,
  /\bWebAssembly\b/,
  /\bURL\b/,
  /\bAudioContext\b/,
  /\bOfflineAudioContext\b/,
  /\bBaseAudioContext\b/,
  /\bWindow\b/,
  /\bDocument\b/,
  /Symbol\.dispose/,
];

const FORBIDDEN_PATH_LEAK_PATTERNS = [
  /\/usr\/local\//,
  /\/home\/[A-Za-z0-9_-]+/,
  /\/Users\/[A-Za-z0-9_-]+/,
  /[A-Za-z]:(?:\\{1,2}|\/)[Uu]sers(?:\\{1,2}|\/)/,
];

function assertFileExists(filePath) {
  if (!existsSync(filePath)) {
    throw new Error(`Required build artifact missing: ${filePath}`);
  }
}

function readCrateVersion() {
  assertFileExists(CRATE_CARGO_TOML);
  const cargoToml = readFileSync(CRATE_CARGO_TOML, "utf8");
  const match = cargoToml.match(/^version\s*=\s*"([^"]+)"/m);
  if (!match || !match[1]) {
    throw new Error(`Failed to parse package version from ${CRATE_CARGO_TOML}`);
  }
  return match[1];
}

function assertDomFreeDeclarations(dtsSource, label) {
  const codeWithoutComments = dtsSource
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/\/\/.*$/gm, "");
  for (const pattern of FORBIDDEN_DOM_TOKENS_IN_NODE_DTS) {
    if (pattern.test(codeWithoutComments)) {
      throw new Error(
        `Generated ${label} contains non-ES2023/DOM token matching ${pattern}`,
      );
    }
  }
}

export function assertZeroPathLeaks(filePath) {
  const text = readFileSync(filePath, "latin1");
  for (const pattern of FORBIDDEN_PATH_LEAK_PATTERNS) {
    if (pattern.test(text)) {
      throw new Error(
        `Workstation path leak matching ${pattern} detected in ${filePath}`,
      );
    }
  }
}

function compileWorkletSdkSubmodule() {
  assertFileExists(SDK_TSCONFIG_PATH);
  const nodeRequire = createRequire(import.meta.url);
  const tscCli = nodeRequire.resolve("typescript/bin/tsc");

  rmSync(SDK_STAGING_DIR, { recursive: true, force: true });
  mkdirSync(SDK_STAGING_DIR, { recursive: true });
  try {
    execFileSync(
      process.execPath,
      [tscCli, "-p", SDK_TSCONFIG_PATH, "--outDir", SDK_STAGING_DIR],
      { cwd: REPO_ROOT, stdio: "inherit" },
    );
    const emittedJs = path.join(SDK_STAGING_DIR, "worklet.js");
    const emittedDts = path.join(SDK_STAGING_DIR, "worklet.d.ts");
    assertFileExists(emittedJs);
    assertFileExists(emittedDts);

    const dtsSource = readFileSync(emittedDts, "utf8");
    assertDomFreeDeclarations(dtsSource, WORKLET_DMTS_FILENAME);

    const targetMjs = path.join(PKG_DIR, WORKLET_MJS_FILENAME);
    const targetDmts = path.join(PKG_DIR, WORKLET_DMTS_FILENAME);
    copyFileSync(emittedJs, targetMjs);
    writeFileSync(targetDmts, dtsSource, "utf8");

    const mjsBytes = readFileSync(targetMjs);
    writeCompressedSidecars(targetMjs, mjsBytes);
  } finally {
    rmSync(SDK_STAGING_DIR, { recursive: true, force: true });
  }
}

function sanitizeBrowserWebDts(rawWebDts) {
  return `${rawWebDts
    .replace(/^\/\*\s*tslint:disable\s*\*\/\r?\n?/gm, "")
    .replace(/^\/\*\s*eslint-disable\s*\*\/\r?\n?/gm, "")
    .replace(/^\s*\[Symbol\.dispose\]\(\):\s*void;\r?\n/gm, "")
    .replace(
      /export function wasm_linear_memory\(\):\s*any;/g,
      "export function wasm_linear_memory(): WebAssembly.Memory | undefined;",
    )
    .replace(
      /readonly wasm_linear_memory:\s*\(\)\s*=>\s*any;/g,
      "readonly wasm_linear_memory: () => WebAssembly.Memory | undefined;",
    )
    .replace(
      /export const wasm_linear_memory:\s*\(\)\s*=>\s*any;/g,
      "export const wasm_linear_memory: () => WebAssembly.Memory | undefined;",
    )
    .replace(/:\s*any(?=[,);])/g, ": unknown")
    .replace(
      /export function initSync\(module:\s*\{\s*module:\s*SyncInitInput(?:;\s*force\?:\s*boolean)?\s*\}\s*\|\s*SyncInitInput\):\s*InitOutput;/g,
      "export function initSync(module: { module: SyncInitInput; force?: boolean } | SyncInitInput): InitOutput;",
    )
    .trim()}\n`;
}

function buildNodeDmtsFromWebDts(rawWebDts) {
  const cleanedBody = sanitizeBrowserWebDts(rawWebDts)
    .replace(
      /export function wasm_linear_memory\(\):\s*WebAssembly\.Memory \| undefined;/g,
      "export function wasm_linear_memory(): WasmMemoryLike | undefined;",
    )
    .replace(
      /readonly wasm_linear_memory:\s*\(\)\s*=>\s*WebAssembly\.Memory \| undefined;/g,
      "readonly wasm_linear_memory: () => WasmMemoryLike | undefined;",
    )
    .replace(
      /export type InitInput\s*=\s*[^;]+;/g,
      "export type InitInput = string | NodeUrlLike | BufferSource | WasmModuleLike;",
    )
    .replace(
      /readonly memory:\s*WebAssembly\.Memory;/g,
      "readonly memory: WasmMemoryLike;",
    )
    .replace(/:\s*WebAssembly\.Table;/g, ": WasmTableLike;")
    .replace(
      /export type SyncInitInput\s*=\s*[^;]+;/g,
      "export type SyncInitInput = BufferSource | WasmModuleLike;",
    )
    .replace(
      /(?:\/\*\*(?:(?!\*\/)[\s\S])*\*\/\s*)?export default function __wbg_init\s*\([^)]*\):\s*Promise<InitOutput>;/,
      [
        "/**",
        " * Returns the pre-instantiated WebAssembly exports handle when called with no arguments,",
        " * or re-initializes synchronously from an explicit file path, URL, bytes, or Module.",
        " */",
        "export default function init(module_or_path?: { module_or_path: InitInput | Promise<InitInput> } | InitInput | Promise<InitInput>): Promise<InitOutput>;",
      ].join("\n"),
    )
    .trim();

  const header = [
    "// Auto-generated Node-safe TypeScript declarations for tonband.",
    '// Compiles cleanly with skipLibCheck: false and lib: ["ES2023"] (no DOM lib required).',
    "",
    "export type BufferSource = ArrayBufferView | ArrayBuffer;",
    "",
    "export interface NodeUrlLike {",
    "    readonly href: string;",
    "}",
    "",
    "export interface WasmMemoryLike {",
    "    readonly buffer: ArrayBuffer;",
    "    grow(delta: number): number;",
    "}",
    "",
    "export interface WasmTableLike {",
    "    readonly length: number;",
    "}",
    "",
    "export type WasmModuleLike = object;",
    "",
  ].join("\n");

  const output = `${header}\n${cleanedBody}\n`;
  assertDomFreeDeclarations(output, NODE_DMTS_FILENAME);
  return output;
}

function buildPackageReadme() {
  return `# \`tonband\`

WebAssembly SDK for the \`tonband\` modular DSP synthesizer (\`WasmModularGraph\`) and the \`Tona\` music language runtime (\`WasmAudioRuntime\`). Runs in Node.js (\`>= 20\`), Electron, Web Workers, and browser \`AudioWorklet\` contexts with TypeScript declarations included.

## 1. Install

\`\`\`bash
npm install tonband
\`\`\`

Package entrypoints:

| Import path | Purpose |
| :--- | :--- |
| \`tonband\` | Auto-selects synchronous Node.js loader or browser ESM bindings |
| \`tonband/worklet\` | Zero-allocation \`PlanarRenderView\`, \`installWorkletPolyfills\`, and \`encodeWavPcm16\` / \`encodeWavFloat32\` |
| \`tonband/node\` | Explicit Node.js ESM loader |
| \`tonband/browser\` | Explicit browser / \`AudioWorklet\` ESM bindings |
| \`tonband/wasm\` | Subpath alias for the raw WebAssembly binary (\`import.meta.resolve("tonband/wasm")\`) |
| \`tonband/tonband_wasm_bg.wasm\` | Raw WebAssembly binary path for Vite \`?url\`, Webpack 5 \`new URL(...)\`, and \`AudioWorklet\` transfer |

## 2. Node.js Quick Start

In Node.js, importing \`tonband\` instantiates the WebAssembly module synchronously. Calling \`await init()\` is idempotent and returns \`{ memory }\` so shared browser and Node.js code can use identical startup logic. Call \`.free()\` on \`WasmModularGraph\` and \`WasmAudioRuntime\` instances when done.

\`\`\`js
import { writeFileSync } from "node:fs";
import init, {
  WasmModularGraph,
  WasmAudioRuntime,
  get_tona_script_completions_json,
  render_tona_script_offline_flac_wasm,
  validate_tona_script_json,
} from "tonband";
import { encodeWavPcm16 } from "tonband/worklet";

await init();

// A. Modular synthesizer graph (PolySynth -> ZdfFilter -> MasterBus)
const sampleRate = 48_000;
const graph = new WasmModularGraph(sampleRate);
graph.spawn_node(1, "PolySynth");
graph.spawn_node(2, "ZdfFilter");
graph.spawn_node(3, "MasterBus");
graph.connect_nodes(1, "out", 2, "in");
graph.connect_nodes(2, "out", 3, "in");
graph.set_master_output(3);

const cutoffIdx = graph.resolve_param_index(2, "cutoff");
graph.set_node_parameter_fast(2, cutoffIdx, 2_200);
graph.note_on(1, 0, 60, 0.85, 0);
graph.note_on(1, 0, 67, 0.80, 0);

const synthPcm = graph.render_interleaved_block(sampleRate);
writeFileSync("synth.wav", encodeWavPcm16(synthPcm, sampleRate));
graph.free();

// B. Tona validation, autocomplete, chunked rendering, and offline FLAC export
const script = \`bpm: 124
lead = PolySynth(waveform: #saw, cutoff: 1.8khz, res: 0.30)
#main 2bars {
    lead [C4 Eb4 G4 Bb4  G4 Eb4 C4 G3]
}
song {
    #main
}
\`;

const report = JSON.parse(validate_tona_script_json(script));
if (!report.ok) {
  throw new Error(JSON.stringify(report.diagnostics));
}

const runtime = new WasmAudioRuntime(sampleRate);
runtime.load_script_quantized(script, 0);
const songPcm = runtime.render_interleaved_block(sampleRate * 2);
writeFileSync("song.wav", encodeWavPcm16(songPcm, sampleRate));
runtime.free();

// One-call offline lossless FLAC render (duration_secs <= 600, sample_rate in 8_000..=96_000 Hz)
writeFileSync("song.flac", render_tona_script_offline_flac_wasm(script, 2.0, sampleRate));

// Context-aware editor autocomplete at a 0-based UTF-8 byte offset
const editorDraft = "pad = ";
const completions = JSON.parse(
  get_tona_script_completions_json(editorDraft, Buffer.byteLength(editorDraft, "utf8")),
);
\`\`\`

## 3. Adaptive Game Music (Macros & Scene Morphing)

\`WasmAudioRuntime\` lets a game or interactive app inspect the sections, tracks, and macros declared in a \`.tona\` file, modulate macros in real time with zero heap allocations, and smoothly transition between scenes.

\`\`\`js
import init, { WasmAudioRuntime } from "tonband";
import { PlanarRenderView, encodeWavPcm16 } from "tonband/worklet";

const wasm = await init();
const runtime = new WasmAudioRuntime(48_000);
runtime.load_script_quantized(gameScoreSource, 0);

// Inspect song metadata dynamically
const tracks = JSON.parse(runtime.list_tracks_json());
const sections = JSON.parse(runtime.list_sections_json()); // e.g. [{ index: 0, name: "explore", start_beat: 0, duration_beats: 8, ... }]
const macros = JSON.parse(runtime.list_macros_json());     // e.g. [{ name: "intensity", value: 0.2, targets: [...] }]

// Modulate a performance macro (0.0..1.0) with zero allocations
runtime.set_macro_value("intensity", 0.85);

// Smoothly morph into #combat over 2 bars (or call runtime.launch_scene("combat", false))
runtime.set_launch_quantize_token("1bar");
runtime.morph_to_section("combat", 2.0);

// Zero-allocation planar rendering (works identically for WasmAudioRuntime and WasmModularGraph)
const view = new PlanarRenderView(runtime, wasm.memory);
const interleaved = new Float32Array(48_000 * 4 * 2);
view.renderInterleavedInto(interleaved);
const wavBytes = encodeWavPcm16(interleaved, 48_000);
runtime.free();
\`\`\`

## 4. Browser \`AudioWorklet\` Setup (Zero Allocation)

Install the worklet polyfills on the main thread (adds RFC 3629 \`TextDecoder\`/\`TextEncoder\` and seeded \`crypto.getRandomValues\` only if the browser omits them in \`AudioWorkletGlobalScope\`), resolve and fetch the \`.wasm\` binary, and transfer its \`ArrayBuffer\` into your \`AudioWorkletNode\` (for standalone \`.worklet.ts\` TypeScript configs importing \`"tonband"\`, include \`lib: ["ES2023", "WebWorker"]\` or \`"DOM"\`):

\`\`\`ts
// main.ts
import { installWorkletPolyfills } from "tonband/worklet";

export async function startSynth(audioContext: AudioContext, script?: string): Promise<AudioWorkletNode> {
  await installWorkletPolyfills(audioContext);
  await audioContext.audioWorklet.addModule(new URL("./synth.worklet.js", import.meta.url));

  // Uses standard import-map / ESM resolution; for Vite \`?url\` or Webpack asset URLs see Section 5.
  const wasmUrl = import.meta.resolve("tonband/wasm");
  const wasmBytes = await (await fetch(wasmUrl)).arrayBuffer();

  const node = new AudioWorkletNode(audioContext, "tona-synth", {
    numberOfInputs: 0,
    numberOfOutputs: 1,
    outputChannelCount: [2],
    processorOptions: { wasmBytes, script },
  });
  node.connect(audioContext.destination);
  await audioContext.resume();
  return node;
}
\`\`\`

Inside the \`AudioWorkletProcessor\`, wrap either \`WasmModularGraph\` or \`WasmAudioRuntime\` in \`PlanarRenderView\`. Cached \`Float32Array\` views are reused across 128-frame blocks and refreshed automatically if WebAssembly linear memory grows:

\`\`\`js
// synth.worklet.js
import init, { WasmAudioRuntime } from "tonband";
import { PlanarRenderView } from "tonband/worklet";

class TonaSynthProcessor extends AudioWorkletProcessor {
  constructor(options) {
    super(options);
    this.view = null;
    this.runtime = null;
    this.port.onmessage = (event) => {
      if (!this.runtime) return;
      if (event.data.type === "macro") {
        this.runtime.set_macro_value(event.data.name, event.data.value);
      } else if (event.data.type === "scene") {
        this.runtime.morph_to_section(event.data.name, event.data.bars ?? 2);
      }
    };
    const { wasmBytes, script } = options.processorOptions;
    init({ module_or_path: wasmBytes }).then((wasm) => {
      const rt = new WasmAudioRuntime(sampleRate);
      if (script) rt.load_script_quantized(script, 0);
      this.runtime = rt;
      this.view = new PlanarRenderView(rt, wasm.memory);
    });
  }

  process(_inputs, outputs) {
    const bus = outputs[0];
    if (!bus || !bus[0]) return true;
    const left = bus[0];
    const right = bus[1] ?? left;
    if (!this.view) {
      left.fill(0);
      right.fill(0);
      return true;
    }
    this.view.renderInto(left, right);
    return true;
  }
}

registerProcessor("tona-synth", TonaSynthProcessor);
\`\`\`

## 5. Bundler Usage (Vite, Webpack 5, esbuild)

- **Vite (React, Svelte, Vue, Three.js, Phaser, PixiJS)**: Resolve the WASM asset with \`import wasmUrl from "tonband/tonband_wasm_bg.wasm?url"\` and bundle the worklet file with \`import workletUrl from "./synth.worklet.ts?worker&url"\`, then call \`await audioContext.audioWorklet.addModule(workletUrl)\` and \`fetch(wasmUrl)\`. If Vite pre-bundling rewrites the WASM path in dev mode, add \`optimizeDeps: { exclude: ["tonband"] }\` to \`vite.config.ts\`.
- **Webpack 5**: \`new URL("tonband/tonband_wasm_bg.wasm", import.meta.url)\` and \`audioContext.audioWorklet.addModule(new URL("./synth.worklet.js", import.meta.url))\` emit static assets out of the box without extra loaders.
- **esbuild**: Build \`synth.worklet.ts\` as a separate \`--format=esm --bundle\` entry and configure \`--loader:.wasm=file\` (or copy \`node_modules/tonband/tonband_wasm_bg.wasm\` alongside your public assets) so the main thread can fetch and transfer the \`ArrayBuffer\`.
- **Electron**: Renderer \`AudioWorklet\` code uses the browser flow above; main-process and utility-process scripts import \`tonband\` directly using the synchronous Node.js entrypoint.

## 6. License

Dual-licensed under \`MIT OR Apache-2.0\` (\`LICENSE-MIT\`, \`LICENSE-APACHE\`).
`;
}

function syncDawBuildPkgDirectory() {
  if (!existsSync(DAW_PKG_DIR) || !existsSync(DAW_BUILD_PKG_DIR)) {
    return;
  }
  for (const entry of readdirSync(DAW_PKG_DIR)) {
    const srcPath = path.join(DAW_PKG_DIR, entry);
    const dstPath = path.join(DAW_BUILD_PKG_DIR, entry);
    if (statSync(srcPath).isFile()) {
      copyFileSync(srcPath, dstPath);
    }
  }
}

async function main() {
  for (const name of [
    WEB_JS_FILENAME,
    WEB_DTS_FILENAME,
    WASM_BIN_FILENAME,
    WASM_DTS_FILENAME,
  ]) {
    assertFileExists(path.join(PKG_DIR, name));
  }
  const rootLicenseMit = path.join(REPO_ROOT, LICENSE_MIT_FILENAME);
  const rootLicenseApache = path.join(REPO_ROOT, LICENSE_APACHE_FILENAME);
  assertFileExists(rootLicenseMit);
  assertFileExists(rootLicenseApache);

  const packageVersion = readCrateVersion();
  compileWorkletSdkSubmodule();

  const webJsPath = path.join(PKG_DIR, WEB_JS_FILENAME);
  const rawWebJs = readFileSync(webJsPath, "utf8");
  const patchedInitHeader = [
    "function initSync(module) {",
    "    let force = false;",
    "    if (module !== undefined) {",
    "        if (Object.getPrototypeOf(module) === Object.prototype) {",
    "            ({ module, force = false } = module);",
    "        } else {",
    "            console.warn('using deprecated parameters for `initSync()`; pass a single object instead');",
    "        }",
    "    }",
    "    if (wasm !== undefined && !force) return wasm;",
  ].join("\n");
  if (!rawWebJs.includes(patchedInitHeader)) {
    const stockInitHeader = [
      "function initSync(module) {",
      "    if (wasm !== undefined) return wasm;",
      "",
      "",
      "    if (module !== undefined) {",
      "        if (Object.getPrototypeOf(module) === Object.prototype) {",
      "            ({module} = module)",
      "        } else {",
      "            console.warn('using deprecated parameters for `initSync()`; pass a single object instead')",
      "        }",
      "    }",
    ].join("\n");
    if (!rawWebJs.includes(stockInitHeader)) {
      throw new Error(
        `${WEB_JS_FILENAME} initSync() header changed; cannot wire explicit re-initialization.`,
      );
    }
    const patchedWebJs = rawWebJs.replace(stockInitHeader, patchedInitHeader);
    writeFileSync(webJsPath, patchedWebJs, "utf8");
    writeCompressedSidecars(webJsPath, Buffer.from(patchedWebJs, "utf8"));
  }
  const webMod = await import(pathToFileURL(webJsPath).href);
  const webExportKeys = Object.keys(webMod).sort();

  for (const required of REQUIRED_WASM_EXPORTS) {
    if (!webExportKeys.includes(required)) {
      throw new Error(
        `${WEB_JS_FILENAME} is missing expected export '${required}'. Found: ${webExportKeys.join(", ")}`,
      );
    }
  }

  const namedExports = webExportKeys.filter(
    (key) => key !== "default" && key !== "initSync",
  );
  const nodeMjsSource = [
    'import { readFileSync } from "node:fs";',
    'import { fileURLToPath } from "node:url";',
    `import { initSync as rawInitSync } from "./${WEB_JS_FILENAME}";`,
    "",
    `const wasmBytes = readFileSync(new URL("./${WASM_BIN_FILENAME}", import.meta.url));`,
    "let activeWasm = rawInitSync({ module: wasmBytes });",
    "",
    "export function initSync(module) {",
    "  activeWasm = rawInitSync(module);",
    "  return activeWasm;",
    "}",
    "",
    "function isBinaryOrWasmModule(val) {",
    "  return (",
    "    ArrayBuffer.isView(val) ||",
    "    val instanceof ArrayBuffer ||",
    "    val instanceof WebAssembly.Module",
    "  );",
    "}",
    "",
    "function isUrlLike(val) {",
    "  return (",
    "    val instanceof URL ||",
    "    (val !== null &&",
    '      typeof val === "object" &&',
    "      !isBinaryOrWasmModule(val) &&",
    '      "href" in val &&',
    '      typeof val.href === "string")',
    "  );",
    "}",
    "",
    "function resolveNodeInitModule(input) {",
    '  if (typeof input === "string") {',
    '    return readFileSync(input.startsWith("file:") ? fileURLToPath(input) : input);',
    "  }",
    "  if (isUrlLike(input)) {",
    "    return readFileSync(fileURLToPath(input.href));",
    "  }",
    "  if (isBinaryOrWasmModule(input)) {",
    "    return input;",
    "  }",
    "  throw new TypeError(",
    '    "init(module_or_path) expected a file path, file: URL, BufferSource, or WebAssembly.Module",',
    "  );",
    "}",
    "",
    "export default async function init(module_or_path) {",
    "  if (module_or_path === undefined) {",
    "    return activeWasm;",
    "  }",
    "  let candidate = await module_or_path;",
    "  if (",
    "    candidate !== null &&",
    '    typeof candidate === "object" &&',
    "    !isBinaryOrWasmModule(candidate) &&",
    "    !isUrlLike(candidate) &&",
    '    "module_or_path" in candidate',
    "  ) {",
    "    candidate = await candidate.module_or_path;",
    "  }",
    "  if (candidate === undefined) {",
    "    return activeWasm;",
    "  }",
    "  const nextWasm = initSync({ module: resolveNodeInitModule(candidate), force: true });",
    "  activeWasm = nextWasm;",
    "  return activeWasm;",
    "}",
    "",
    "export {",
    ...namedExports.map((name) => `  ${name},`),
    `} from "./${WEB_JS_FILENAME}";`,
    "",
  ].join("\n");

  const webDtsPath = path.join(PKG_DIR, WEB_DTS_FILENAME);
  const wasmDtsPath = path.join(PKG_DIR, WASM_DTS_FILENAME);
  const rawWebDts = readFileSync(webDtsPath, "utf8");
  const rawWasmDts = readFileSync(wasmDtsPath, "utf8");
  const cleanWebDts = sanitizeBrowserWebDts(rawWebDts);
  const cleanWasmDts = sanitizeBrowserWebDts(rawWasmDts);
  const nodeDmtsSource = buildNodeDmtsFromWebDts(cleanWebDts);

  const nodeMjsPath = path.join(PKG_DIR, NODE_MJS_FILENAME);
  const nodeDmtsPath = path.join(PKG_DIR, NODE_DMTS_FILENAME);
  writeFileSync(webDtsPath, cleanWebDts, "utf8");
  writeFileSync(wasmDtsPath, cleanWasmDts, "utf8");
  writeFileSync(nodeMjsPath, nodeMjsSource, "utf8");
  writeFileSync(nodeDmtsPath, nodeDmtsSource, "utf8");

  copyFileSync(rootLicenseMit, path.join(PKG_DIR, LICENSE_MIT_FILENAME));
  copyFileSync(rootLicenseApache, path.join(PKG_DIR, LICENSE_APACHE_FILENAME));
  writeFileSync(
    path.join(PKG_DIR, README_FILENAME),
    buildPackageReadme(),
    "utf8",
  );

  const repositoryMetadata = {
    type: REPOSITORY_TYPE,
    url: REPOSITORY_URL,
    directory: REPOSITORY_DIRECTORY,
  };

  const publishedFiles = [
    WASM_BIN_FILENAME,
    WASM_DTS_FILENAME,
    WEB_JS_FILENAME,
    WEB_DTS_FILENAME,
    NODE_MJS_FILENAME,
    NODE_DMTS_FILENAME,
    WORKLET_MJS_FILENAME,
    WORKLET_DMTS_FILENAME,
    README_FILENAME,
    LICENSE_MIT_FILENAME,
    LICENSE_APACHE_FILENAME,
  ];

  const packageJson = {
    name: "tonband",
    version: packageVersion,
    description:
      "WebAssembly modular synthesizer (WasmModularGraph) and Tona adaptive music runtime (WasmAudioRuntime) for Node.js, web apps, games, and AudioWorklet.",
    keywords: PACKAGE_KEYWORDS,
    homepage: HOMEPAGE_URL,
    bugs: {
      url: BUGS_URL,
    },
    license: "MIT OR Apache-2.0",
    repository: repositoryMetadata,
    engines: {
      node: MIN_NODE_ENGINE,
    },
    publishConfig: {
      access: "public",
    },
    type: "module",
    main: `./${WEB_JS_FILENAME}`,
    module: `./${WEB_JS_FILENAME}`,
    types: `./${WEB_DTS_FILENAME}`,
    exports: {
      ".": {
        node: {
          types: `./${NODE_DMTS_FILENAME}`,
          import: `./${NODE_MJS_FILENAME}`,
          default: `./${NODE_MJS_FILENAME}`,
        },
        browser: {
          types: `./${WEB_DTS_FILENAME}`,
          import: `./${WEB_JS_FILENAME}`,
          default: `./${WEB_JS_FILENAME}`,
        },
        types: `./${WEB_DTS_FILENAME}`,
        import: `./${WEB_JS_FILENAME}`,
        default: `./${WEB_JS_FILENAME}`,
      },
      "./worklet": {
        types: `./${WORKLET_DMTS_FILENAME}`,
        import: `./${WORKLET_MJS_FILENAME}`,
        default: `./${WORKLET_MJS_FILENAME}`,
      },
      "./node": {
        types: `./${NODE_DMTS_FILENAME}`,
        import: `./${NODE_MJS_FILENAME}`,
        default: `./${NODE_MJS_FILENAME}`,
      },
      "./browser": {
        types: `./${WEB_DTS_FILENAME}`,
        import: `./${WEB_JS_FILENAME}`,
        default: `./${WEB_JS_FILENAME}`,
      },
      "./wasm": `./${WASM_BIN_FILENAME}`,
      [`./${WASM_BIN_FILENAME}`]: `./${WASM_BIN_FILENAME}`,
      "./package.json": "./package.json",
    },
    files: publishedFiles,
    sideEffects: [`./${NODE_MJS_FILENAME}`],
  };

  writeFileSync(
    path.join(PKG_DIR, PACKAGE_JSON_FILENAME),
    `${JSON.stringify(packageJson, null, 2)}\n`,
    "utf8",
  );

  if (existsSync(DAW_PKG_DIR)) {
    const dawGitignorePath = path.join(DAW_PKG_DIR, ".gitignore");
    if (!existsSync(dawGitignorePath)) {
      writeFileSync(dawGitignorePath, "*\n", "utf8");
    }
    const dawPackageJson = {
      name: "tonband-wasm",
      description:
        "WASM bindings exposing the flacenc FLAC encoder and Tona AudioRuntime to Tona Studio and AudioWorkletProcessor.",
      version: packageVersion,
      license: "MIT OR Apache-2.0",
      repository: repositoryMetadata,
      files: [WASM_BIN_FILENAME, WEB_JS_FILENAME, WEB_DTS_FILENAME],
      browser: WEB_JS_FILENAME,
      types: WEB_DTS_FILENAME,
    };
    writeFileSync(
      path.join(DAW_PKG_DIR, PACKAGE_JSON_FILENAME),
      `${JSON.stringify(dawPackageJson, null, 2)}\n`,
      "utf8",
    );
    syncDawBuildPkgDirectory();
  }

  for (const name of [...publishedFiles, PACKAGE_JSON_FILENAME]) {
    assertZeroPathLeaks(path.join(PKG_DIR, name));
  }

  // Verify export parity between browser and Node entrypoints plus worklet submodule smoke test.
  const nodeMod = await import(pathToFileURL(nodeMjsPath).href);
  const nodeExportKeys = Object.keys(nodeMod).sort();
  if (JSON.stringify(webExportKeys) !== JSON.stringify(nodeExportKeys)) {
    throw new Error(
      `Export mismatch between ${WEB_JS_FILENAME} (${webExportKeys.join(", ")}) and ${NODE_MJS_FILENAME} (${nodeExportKeys.join(", ")})`,
    );
  }
  const initOut = await nodeMod.default();
  if (!initOut || !(initOut.memory instanceof WebAssembly.Memory)) {
    throw new Error(
      `${NODE_MJS_FILENAME} default init() did not return WebAssembly.Memory`,
    );
  }

  const workletMjsPath = path.join(PKG_DIR, WORKLET_MJS_FILENAME);
  const workletMod = await import(pathToFileURL(workletMjsPath).href);
  for (const required of REQUIRED_WORKLET_EXPORTS) {
    if (!(required in workletMod)) {
      throw new Error(
        `${WORKLET_MJS_FILENAME} is missing expected export '${required}'`,
      );
    }
  }

  const probeGraph = new nodeMod.WasmModularGraph(SAMPLE_RATE_PROBE_HZ);
  try {
    const view = new workletMod.PlanarRenderView(probeGraph, initOut.memory);
    const left = new Float32Array(PROBE_QUANTUM_FRAMES);
    const right = new Float32Array(PROBE_QUANTUM_FRAMES);
    if (view.renderInto(left, right) !== PROBE_QUANTUM_FRAMES) {
      throw new Error("PlanarRenderView probe failed on WasmModularGraph");
    }
  } finally {
    probeGraph.free();
  }

  const probeRuntime = new nodeMod.WasmAudioRuntime(SAMPLE_RATE_PROBE_HZ);
  try {
    const rtView = new workletMod.PlanarRenderView(
      probeRuntime,
      initOut.memory,
    );
    const quantum = rtView.renderQuantum(PROBE_QUANTUM_FRAMES);
    if (quantum.frames !== PROBE_QUANTUM_FRAMES) {
      throw new Error("PlanarRenderView probe failed on WasmAudioRuntime");
    }
  } finally {
    probeRuntime.free();
  }
}

const isMainEntrypoint =
  process.argv[1] !== undefined &&
  path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (isMainEntrypoint) {
  await main();
}
