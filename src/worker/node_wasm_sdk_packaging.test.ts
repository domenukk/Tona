import { execFileSync, spawnSync } from "node:child_process";
import fs from "node:fs";
import { createRequire } from "node:module";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { describe, expect, it } from "vitest";

import initWasm, {
  WasmModularGraph,
  initSync,
} from "../../examples/web_embedding/pkg/tonband_wasm.node.mjs";
import { PlanarRenderView } from "../../examples/web_embedding/pkg/worklet.mjs";

const REPO_ROOT = path.resolve(__dirname, "..", "..");
const PKG_DIR = path.join(REPO_ROOT, "examples", "web_embedding", "pkg");
const DAW_PKG_DIR = path.join(REPO_ROOT, "tona", "web", "pkg");
const ANALYZE_AUDIO_PY = path.join(REPO_ROOT, "scripts", "analyze_audio.py");

const AUDIO_ENGINE_EXAMPLE_MJS = path.join(
  REPO_ROOT,
  "examples",
  "node_embedding",
  "audio_engine_node.mjs",
);
const TONA_EXAMPLE_MJS = path.join(
  REPO_ROOT,
  "examples",
  "node_embedding",
  "tona_node.mjs",
);
const ADAPTIVE_GAME_EXAMPLE_MJS = path.join(
  REPO_ROOT,
  "examples",
  "node_embedding",
  "adaptive_game_music.mjs",
);

const SAMPLE_RATE_HZ = 48_000;
const WORKLET_QUANTUM_FRAMES = 128;
const EXPECTED_TELEMETRY_FLOATS = 768;
const FLAC_HEADER_MIN_BYTES = 42;

interface AnalyzeAudioJsonReport {
  readonly sample_rate: number;
  readonly channels: number;
  readonly duration_seconds: number;
  readonly peak_dbfs: number;
  readonly rms_dbfs: number;
  readonly clipped_sample_ratio: number;
  readonly true_peak_dbtp: number | null;
  readonly defects: readonly string[];
}

function assertFlacStreamInfo(
  flacBytes: Uint8Array,
  expectedSampleRateHz: number,
  expectedChannels: number,
  expectedBitsPerSample: number,
  expectedFrames: number,
): void {
  expect(flacBytes.byteLength).toBeGreaterThan(FLAC_HEADER_MIN_BYTES);
  expect(Buffer.from(flacBytes.subarray(0, 4)).toString("ascii")).toBe("fLaC");
  expect((flacBytes[4] ?? 0xff) & 0x7f).toBe(0);

  const view = new DataView(
    flacBytes.buffer,
    flacBytes.byteOffset,
    flacBytes.byteLength,
  );
  const hi = BigInt(view.getUint32(18, false));
  const lo = BigInt(view.getUint32(22, false));
  const packed = (hi << 32n) | lo;

  expect(Number(packed >> 44n)).toBe(expectedSampleRateHz);
  expect(Number((packed >> 41n) & 0x07n) + 1).toBe(expectedChannels);
  expect(Number((packed >> 36n) & 0x1fn) + 1).toBe(expectedBitsPerSample);
  expect(Number(packed & 0x000f_ffff_ffffn)).toBe(expectedFrames);
}

function assertCleanAudioAnalysis(wavPath: string): AnalyzeAudioJsonReport {
  const res = spawnSync("python3", [ANALYZE_AUDIO_PY, wavPath, "--json"], {
    cwd: REPO_ROOT,
    encoding: "utf8",
  });
  expect(
    res.status,
    `analyze_audio failed on ${wavPath}:\n${res.stdout}\n${res.stderr}`,
  ).toBe(0);
  const report = JSON.parse(res.stdout) as AnalyzeAudioJsonReport;
  expect(report.defects).toEqual([]);
  expect(report.clipped_sample_ratio).toBe(0);
  expect(Number.isFinite(report.peak_dbfs)).toBe(true);
  expect(Number.isFinite(report.rms_dbfs)).toBe(true);
  expect(report.peak_dbfs).toBeLessThan(0);
  if (report.true_peak_dbtp !== null) {
    expect(Number.isFinite(report.true_peak_dbtp)).toBe(true);
    expect(report.true_peak_dbtp).toBeLessThan(0);
  }
  return report;
}

function makeTempDir(prefix: string): string {
  return fs.mkdtempSync(path.join(os.tmpdir(), prefix));
}

describe("tonband npm tarball packaging & Node embedding examples", () => {
  it(
    "installs cleanly from a real `npm pack` .tgz tarball and passes strict Node + Browser tsc",
    { timeout: 30_000 },
    () => {
      const tempRoot = makeTempDir("tonband-tgz-install-");
      try {
        const packStdout = execFileSync(
          "npm",
          ["pack", "--pack-destination", tempRoot],
          {
            cwd: PKG_DIR,
            encoding: "utf8",
            stdio: "pipe",
          },
        );
        const tarballName =
          packStdout
            .trim()
            .split(/\r?\n/)
            .map((line) => line.trim())
            .filter((line) => line.endsWith(".tgz"))
            .pop() ?? "";
        expect(tarballName).toMatch(/^tonband-\d+\.\d+\.\d+\.tgz$/);

        const tarballPath = path.join(tempRoot, tarballName);
        const installedPkgDir = path.join(
          tempRoot,
          "consumer",
          "node_modules",
          "tonband",
        );
        fs.mkdirSync(installedPkgDir, { recursive: true });
        execFileSync(
          "tar",
          ["-xzf", tarballPath, "--strip-components=1", "-C", installedPkgDir],
          {
            stdio: "pipe",
          },
        );
        expect(fs.lstatSync(installedPkgDir).isSymbolicLink()).toBe(false);

        const consumerPkgPath = path.join(tempRoot, "consumer", "package.json");
        fs.writeFileSync(
          consumerPkgPath,
          JSON.stringify(
            { name: "cleanroom-consumer", private: true, type: "module" },
            null,
            2,
          ),
          "utf8",
        );

        const packedMeta = JSON.parse(
          fs.readFileSync(path.join(installedPkgDir, "package.json"), "utf8"),
        ) as {
          readonly name: string;
          readonly homepage: string;
          readonly bugs: { readonly url: string };
          readonly engines: { readonly node: string };
          readonly publishConfig: { readonly access: string };
          readonly keywords: readonly string[];
          readonly exports: Record<string, unknown>;
        };
        expect(packedMeta.name).toBe("tonband");
        expect(packedMeta.homepage).toBe(
          "https://github.com/domenukk/tona#readme",
        );
        expect(packedMeta.bugs.url).toBe(
          "https://github.com/domenukk/tona/issues",
        );
        expect(packedMeta.engines.node).toBe(">=20.0.0");
        expect(packedMeta.publishConfig.access).toBe("public");
        expect(packedMeta.keywords.length).toBeGreaterThanOrEqual(8);
        expect("./worklet" in packedMeta.exports).toBe(true);
        expect("./wasm" in packedMeta.exports).toBe(true);
        expect("./package.json" in packedMeta.exports).toBe(true);
        const consumerReq = createRequire(consumerPkgPath);
        expect(consumerReq.resolve("tonband/package.json")).toContain(
          "package.json",
        );
        expect(consumerReq.resolve("tonband/wasm")).toContain(
          "tonband_wasm_bg.wasm",
        );

        const consumerRunnerPath = path.join(tempRoot, "consumer", "run.mjs");
        fs.writeFileSync(
          consumerRunnerPath,
          [
            "import init, {",
            "  WasmModularGraph,",
            "  WasmAudioRuntime,",
            "  get_tona_script_completions_json,",
            "  render_tona_script_offline_flac_wasm,",
            "  render_tona_script_offline_wav16_wasm,",
            "  validate_tona_script_json,",
            '} from "tonband";',
            "import {",
            "  PlanarRenderView,",
            "  buildWorkletPolyfillDataUrl,",
            "  encodeWavFloat32,",
            "  encodeWavPcm16,",
            '} from "tonband/worklet";',
            "",
            "const wasm = await init();",
            "const g = new WasmModularGraph(48_000);",
            'g.spawn_node(1, "PolySynth");',
            "g.set_master_output(1);",
            "g.note_on(1, 0, 60, 0.8, 0);",
            "const gView = new PlanarRenderView(g, wasm.memory);",
            "const interleaved = new Float32Array(256 * 2);",
            "const gFrames = gView.renderInterleavedInto(interleaved);",
            "const wav16 = encodeWavPcm16(interleaved, 48_000);",
            "const wav32 = encodeWavFloat32(interleaved, 48_000);",
            "g.free();",
            "",
            'const score = "bpm: 120\\nlead = PolySynth(waveform: #saw)\\nmacro m = 0.3 { lead.cutoff: 500hz..4khz }\\n#explore 1bar { lead [C4 E4 G4 C5] }\\n#combat 1bar { lead [C5 G4 E4 C4] }\\nsong { #explore  #combat }\\n";',
            "const valid = JSON.parse(validate_tona_script_json(score));",
            "const rt = new WasmAudioRuntime(48_000);",
            "rt.load_script_quantized(score, 0);",
            "const sections = JSON.parse(rt.list_sections_json()).map((s) => s.name);",
            "const tracks = JSON.parse(rt.list_tracks_json()).map((t) => t.name);",
            "const macros = JSON.parse(rt.list_macros_json()).map((m) => m.name);",
            'const macroOk = rt.set_macro_value("m", 0.8);',
            "const rtPcm = rt.render_interleaved_block(256);",
            "rt.free();",
            "",
            "const flac = render_tona_script_offline_flac_wasm(score, 0.25, 48_000);",
            "const wavOff = render_tona_script_offline_wav16_wasm(score, 0.25, 48_000);",
            'const comps = JSON.parse(get_tona_script_completions_json("x = ", 4));',
            "const polyUrl = buildWorkletPolyfillDataUrl([1, 2]);",
            "process.stdout.write(JSON.stringify({",
            "  valid: valid.ok, gFrames, wav16Len: wav16.byteLength, wav32Len: wav32.byteLength,",
            "  sections, tracks, macros, macroOk, rtPcmLen: rtPcm.length,",
            '  flacMagic: Buffer.from(flac.subarray(0, 4)).toString("ascii"),',
            '  wavMagic: Buffer.from(wavOff.subarray(0, 4)).toString("ascii"),',
            '  compCount: comps.length, hasPolyUrl: polyUrl.startsWith("data:text/javascript"),',
            "}));",
          ].join("\n"),
          "utf8",
        );

        const runStdout = execFileSync(process.execPath, [consumerRunnerPath], {
          cwd: path.join(tempRoot, "consumer"),
          encoding: "utf8",
          stdio: "pipe",
        });
        const result = JSON.parse(runStdout) as {
          readonly valid: boolean;
          readonly gFrames: number;
          readonly wav16Len: number;
          readonly wav32Len: number;
          readonly sections: readonly string[];
          readonly tracks: readonly string[];
          readonly macros: readonly string[];
          readonly macroOk: boolean;
          readonly rtPcmLen: number;
          readonly flacMagic: string;
          readonly wavMagic: string;
          readonly compCount: number;
          readonly hasPolyUrl: boolean;
        };
        expect(result.valid).toBe(true);
        expect(result.gFrames).toBe(256);
        expect(result.wav16Len).toBe(44 + 256 * 2 * 2);
        expect(result.wav32Len).toBe(56 + 256 * 2 * 4);
        expect(result.sections).toEqual(["explore", "combat"]);
        expect(result.tracks).toContain("lead");
        expect(result.macros).toEqual(["m"]);
        expect(result.macroOk).toBe(true);
        expect(result.rtPcmLen).toBe(512);
        expect(result.flacMagic).toBe("fLaC");
        expect(result.wavMagic).toBe("RIFF");
        expect(result.compCount).toBeGreaterThan(20);
        expect(result.hasPolyUrl).toBe(true);

        const nodeRequire = createRequire(import.meta.url);
        const tscCli = nodeRequire.resolve("typescript/bin/tsc");
        const consumerDir = path.join(tempRoot, "consumer");

        fs.writeFileSync(
          path.join(consumerDir, "node_consumer.mts"),
          [
            "import init, {",
            "  WasmModularGraph,",
            "  WasmAudioRuntime,",
            "  get_tona_script_completions_json,",
            "  initSync,",
            "  render_tona_script_offline_flac_wasm,",
            "  type InitOutput,",
            '} from "tonband";',
            'import initNode from "tonband/node";',
            "import {",
            "  PlanarRenderView,",
            "  buildWorkletPolyfillDataUrl,",
            "  encodeWavFloat32,",
            "  encodeWavPcm16,",
            "  installWorkletPolyfills,",
            "  type PlanarWasmSource,",
            '} from "tonband/worklet";',
            "",
            "export async function checkNodeConsumer(): Promise<number> {",
            "  const wasm: InitOutput = await init();",
            "  const wasm2: InitOutput = await initNode();",
            "  void wasm2;",
            "  void initSync;",
            "  const g = new WasmModularGraph(48_000);",
            "  const rt = new WasmAudioRuntime(48_000);",
            "  const sources: readonly PlanarWasmSource[] = [g, rt];",
            "  const gView = new PlanarRenderView(g, wasm.memory);",
            "  const rtView = new PlanarRenderView(rt, wasm.memory);",
            "  const q = gView.renderQuantum(128);",
            "  const n = rtView.renderInto(new Float32Array(128), new Float32Array(128));",
            '  rt.set_macro_value("energy", 0.5);',
            "  const info = rt.list_sections_json() + rt.list_tracks_json() + rt.list_macros_json();",
            "  const pcm = rt.render_interleaved_block(128);",
            "  const wav = encodeWavPcm16(pcm, 48_000);",
            "  const wavF = encodeWavFloat32(pcm, 48_000);",
            '  const flac = render_tona_script_offline_flac_wasm("bpm: 120\\n", 0.5, 48_000);',
            '  const comps = get_tona_script_completions_json("a = ", 4);',
            "  await installWorkletPolyfills({ audioWorklet: { async addModule() {} } }, [1, 2]);",
            "  const url = buildWorkletPolyfillDataUrl();",
            "  g.free();",
            "  rt.free();",
            "  return sources.length + q.frames + n + info.length + wav.length + wavF.length + flac.length + comps.length + url.length;",
            "}",
            "",
          ].join("\n"),
          "utf8",
        );

        fs.writeFileSync(
          path.join(consumerDir, "browser_consumer.ts"),
          [
            'import init, { WasmModularGraph, WasmAudioRuntime, render_tona_script_offline_flac_wasm } from "tonband";',
            'import initBrowser from "tonband/browser";',
            'import { PlanarRenderView, encodeWavFloat32, encodeWavPcm16, installWorkletPolyfills } from "tonband/worklet";',
            "",
            "export async function checkBrowserConsumer(ctx: AudioContext, offline: OfflineAudioContext, wasmBytes: ArrayBuffer): Promise<number> {",
            "  await installWorkletPolyfills(ctx);",
            "  await installWorkletPolyfills(offline, [7, 11]);",
            "  const wasm = await init({ module_or_path: wasmBytes });",
            "  void initBrowser;",
            "  const g = new WasmModularGraph(ctx.sampleRate);",
            "  const rt = new WasmAudioRuntime(ctx.sampleRate);",
            "  const gView = new PlanarRenderView(g, wasm.memory);",
            "  const rtView = new PlanarRenderView(rt, wasm.memory);",
            "  const outL = new Float32Array(128);",
            "  const outR = new Float32Array(128);",
            "  gView.renderInto(outL, outR);",
            "  rtView.renderInto(outL, outR);",
            "  const flac = render_tona_script_offline_flac_wasm(rt.list_sections_json(), 0.25, 48_000);",
            "  const wav = encodeWavPcm16(rt.render_interleaved_block(128), 48_000);",
            "  const wav32 = encodeWavFloat32(g.render_interleaved_block(128), 48_000);",
            "  g.free();",
            "  rt.free();",
            "  return flac.byteLength + wav.byteLength + wav32.byteLength;",
            "}",
            "",
          ].join("\n"),
          "utf8",
        );

        const configs: readonly {
          readonly name: string;
          readonly json: Record<string, unknown>;
        }[] = [
          {
            name: "tsconfig.pure-node.json",
            json: {
              compilerOptions: {
                target: "ES2023",
                module: "NodeNext",
                moduleResolution: "NodeNext",
                lib: ["ES2023"],
                strict: true,
                skipLibCheck: false,
                noEmit: true,
                types: [],
              },
              include: ["node_consumer.mts"],
            },
          },
          {
            name: "tsconfig.node-types.json",
            json: {
              compilerOptions: {
                target: "ES2023",
                module: "NodeNext",
                moduleResolution: "NodeNext",
                lib: ["ES2023"],
                strict: true,
                skipLibCheck: false,
                noEmit: true,
                typeRoots: [path.join(REPO_ROOT, "node_modules", "@types")],
                types: ["node"],
              },
              include: ["node_consumer.mts"],
            },
          },
          {
            name: "tsconfig.browser.json",
            json: {
              compilerOptions: {
                target: "ES2023",
                module: "ESNext",
                moduleResolution: "bundler",
                customConditions: ["browser"],
                lib: ["ES2023", "DOM"],
                strict: true,
                skipLibCheck: false,
                noEmit: true,
                types: [],
              },
              include: ["browser_consumer.ts"],
            },
          },
        ];

        for (const cfg of configs) {
          const cfgPath = path.join(consumerDir, cfg.name);
          fs.writeFileSync(cfgPath, JSON.stringify(cfg.json, null, 2), "utf8");
          const tscRes = spawnSync(
            process.execPath,
            [tscCli, "-p", cfgPath, "--noEmit"],
            {
              cwd: consumerDir,
              encoding: "utf8",
            },
          );
          expect(
            tscRes.status,
            `${cfg.name} failed:\n${tscRes.stdout}\n${tscRes.stderr}`,
          ).toBe(0);
        }
      } finally {
        fs.rmSync(tempRoot, { recursive: true, force: true });
      }
    },
  );

  it(
    "executes all 3 examples/node_embedding/*.mjs scripts with clean analyze_audio.py masters and 0 path leaks",
    { timeout: 30_000 },
    () => {
      const tempOutDir = makeTempDir("tonband-examples-e2e-");
      try {
        const engineWavPath = path.join(tempOutDir, "engine_demo.wav");
        const engineReport = JSON.parse(
          execFileSync(
            process.execPath,
            [AUDIO_ENGINE_EXAMPLE_MJS, engineWavPath],
            {
              cwd: REPO_ROOT,
              encoding: "utf8",
              stdio: "pipe",
            },
          ).trim(),
        ) as {
          readonly peakL: number;
          readonly peakR: number;
          readonly outputPath: string;
        };
        expect(engineReport.outputPath).toBe(engineWavPath);
        expect(engineReport.peakL).toBeGreaterThan(0.05);
        expect(engineReport.peakR).toBeGreaterThan(0.05);
        assertCleanAudioAnalysis(engineWavPath);

        const tonaSubDir = path.join(tempOutDir, "tona_out");
        const tonaReport = JSON.parse(
          execFileSync(process.execPath, [TONA_EXAMPLE_MJS, tonaSubDir], {
            cwd: REPO_ROOT,
            encoding: "utf8",
            stdio: "pipe",
          }).trim(),
        ) as {
          readonly bpm: number;
          readonly realtimeFrames: number;
          readonly telemetryFloats: number;
          readonly completionCount: number;
          readonly realtimeWavPath: string;
          readonly flacPath: string;
          readonly offlineFlacPath: string;
          readonly wavPath: string;
        };
        expect(tonaReport.bpm).toBe(124);
        expect(tonaReport.telemetryFloats).toBe(EXPECTED_TELEMETRY_FLOATS);
        expect(tonaReport.completionCount).toBeGreaterThan(20);
        assertFlacStreamInfo(
          fs.readFileSync(tonaReport.flacPath),
          48_000,
          2,
          16,
          tonaReport.realtimeFrames,
        );
        assertFlacStreamInfo(
          fs.readFileSync(tonaReport.offlineFlacPath),
          48_000,
          2,
          16,
          96_000,
        );
        assertCleanAudioAnalysis(tonaReport.realtimeWavPath);
        assertCleanAudioAnalysis(tonaReport.wavPath);

        const gameSubDir = path.join(tempOutDir, "adaptive_game_out");
        const gameReport = JSON.parse(
          execFileSync(
            process.execPath,
            [ADAPTIVE_GAME_EXAMPLE_MJS, gameSubDir],
            {
              cwd: REPO_ROOT,
              encoding: "utf8",
              stdio: "pipe",
            },
          ).trim(),
        ) as {
          readonly bpm: number;
          readonly frames: number;
          readonly sections: readonly string[];
          readonly tracks: readonly string[];
          readonly macros: readonly string[];
          readonly wavPath: string;
          readonly flacPath: string;
        };
        expect(gameReport.bpm).toBe(120);
        expect(gameReport.sections).toEqual(["explore", "combat", "victory"]);
        expect(gameReport.tracks).toEqual([
          "bass",
          "hat",
          "kick",
          "lead",
          "pad",
          "snare",
        ]);
        expect(gameReport.macros).toEqual(["intensity", "space"]);
        assertFlacStreamInfo(
          fs.readFileSync(gameReport.flacPath),
          48_000,
          2,
          16,
          gameReport.frames,
        );
        assertCleanAudioAnalysis(gameReport.wavPath);

        const currentUser = os.userInfo().username;
        const forbiddenTokens = [
          `/${"usr"}/${"local"}/`,
          `/${"home"}/`,
          `/${"Users"}/`,
          os.homedir(),
          ...(currentUser.length >= 3
            ? [`/${currentUser}/`, `\\${currentUser}\\`]
            : []),
        ];
        const pkgDirs = [
          PKG_DIR,
          ...(fs.existsSync(DAW_PKG_DIR) ? [DAW_PKG_DIR] : []),
        ];
        for (const dir of pkgDirs) {
          for (const entry of fs.readdirSync(dir)) {
            const fullPath = path.join(dir, entry);
            if (!fs.statSync(fullPath).isFile()) {
              continue;
            }
            const raw = fs.readFileSync(fullPath, "latin1");
            for (const token of forbiddenTokens) {
              expect(
                raw.includes(token),
                `Path token '${token}' leaked in ${entry}`,
              ).toBe(false);
            }
          }
        }
      } finally {
        fs.rmSync(tempOutDir, { recursive: true, force: true });
      }
    },
  );

  it("declares Node-only sideEffects and keeps init() synchronized with initSync()", async () => {
    const pkgMeta = JSON.parse(
      fs.readFileSync(path.join(PKG_DIR, "package.json"), "utf8"),
    ) as { readonly sideEffects: unknown };
    expect(pkgMeta.sideEffects).toEqual(["./tonband_wasm.node.mjs"]);

    const wasmPath = path.join(PKG_DIR, "tonband_wasm_bg.wasm");
    const wasmBytes = fs.readFileSync(wasmPath);
    const defaultOut = await initWasm();
    expect(defaultOut.memory).toBeInstanceOf(WebAssembly.Memory);

    const syncOut = initSync({ module: wasmBytes, force: true });
    expect((await initWasm()).memory).toBe(syncOut.memory);

    const fromBytes = await initWasm(wasmBytes);
    expect(fromBytes.memory).not.toBe(syncOut.memory);
    const fromUrl = await initWasm(pathToFileURL(wasmPath));
    expect(fromUrl.memory).not.toBe(fromBytes.memory);
    const fromWrapped = await initWasm({
      module_or_path: Promise.resolve(wasmPath),
    });
    expect(fromWrapped.memory).not.toBe(fromUrl.memory);
    await expect(
      initWasm(new Uint8Array([0xde, 0xad, 0xbe, 0xef])),
    ).rejects.toThrow();
    await expect(
      initWasm(path.join(PKG_DIR, "package.json")),
    ).rejects.toThrow();
    expect(await initWasm()).toBe(fromWrapped);

    const graph = new WasmModularGraph(SAMPLE_RATE_HZ);
    try {
      expect(graph.spawn_node(1, "Oscillator")).toBe(true);
      expect(graph.set_master_output(1)).toBe(true);
      const view = new PlanarRenderView(graph, fromWrapped.memory);
      const block = view.renderQuantum(WORKLET_QUANTUM_FRAMES);
      expect(block.frames).toBe(WORKLET_QUANTUM_FRAMES);
      expect(block.left.every(Number.isFinite)).toBe(true);
    } finally {
      graph.free();
    }
  });
});
