/**
 * Cross-platform WebAssembly builder (`npm run build:wasm`, `build:wasm:fast`,
 * `build:wasm:embed`, `build:wasm:embed:pack`).
 *
 * Replaces POSIX-only inline shell expansion (`RUSTFLAGS="..."`, `${VAR:-...}`,
 * `if [ ... ]; then gzip ...; fi`) with strongly-typed Node APIs (`CARGO_ENCODED_RUSTFLAGS`,
 * `CARGO_TARGET_DIR`, `zlib.gzipSync`, `zlib.brotliCompressSync`) so all four WASM build targets run identically
 * on Windows `cmd.exe`, PowerShell, macOS, and `--without-amaro` Linux Node builds.
 */

import { execFileSync } from 'node:child_process';
import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';
import * as zlib from 'node:zlib';

type WasmBuildMode = 'release' | 'fast' | 'embed' | 'embed-pack';

const VALID_MODES: readonly WasmBuildMode[] = ['release', 'fast', 'embed', 'embed-pack'];
const GZIP_LEVEL = 9;
const BROTLI_QUALITY = 9;
const CARGO_JOBS = '4';
const DEFAULT_BINARYEN_CORES = '4';
const FAT_LTO_CONFIG_ARGS: readonly string[] = [
  '--config',
  'profile.wasm-release.lto="fat"',
  '--config',
  'profile.wasm-release.codegen-units=1',
];

const WASM_OPT_FLAGS: readonly string[] = [
  '-Oz',
  '--converge',
  '--low-memory-unused',
  '--enable-reference-types',
  '--enable-multivalue',
  '--enable-bulk-memory',
  '--enable-simd',
  '--enable-mutable-globals',
  '--enable-nontrapping-float-to-int',
  '--enable-sign-ext',
  '--strip-debug',
];

function nonEmptyEnv(name: string, fallback: string): string {
  const raw = process.env[name];
  if (typeof raw === 'string' && raw.trim().length > 0) {
    return raw.trim();
  }
  return fallback;
}

function parseMode(argv: readonly string[]): WasmBuildMode {
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === '--mode' && i + 1 < argv.length) {
      const candidate = argv[i + 1] as WasmBuildMode;
      if (VALID_MODES.includes(candidate)) {
        return candidate;
      }
      throw new Error(`Invalid --mode "${argv[i + 1]}"; expected one of: ${VALID_MODES.join(', ')}`);
    }
    if (arg.startsWith('--mode=')) {
      const candidate = arg.slice('--mode='.length) as WasmBuildMode;
      if (VALID_MODES.includes(candidate)) {
        return candidate;
      }
      throw new Error(`Invalid ${arg}; expected one of: ${VALID_MODES.join(', ')}`);
    }
  }
  throw new Error(`Missing required --mode <${VALID_MODES.join('|')}> argument`);
}

const mode = parseMode(process.argv.slice(1));
const REPO_ROOT = path.resolve(__dirname, '..');
const HOME_DIR = os.homedir();
const RUSTUP_HOME = nonEmptyEnv('RUSTUP_HOME', path.join(HOME_DIR, '.rustup'));
const CARGO_HOME = nonEmptyEnv('CARGO_HOME', path.join(HOME_DIR, '.cargo'));
const CARGO_TARGET_DIR = path.resolve(
  REPO_ROOT,
  nonEmptyEnv('CARGO_TARGET_DIR', path.join(REPO_ROOT, 'target')),
);
const BINARYEN_CORES = nonEmptyEnv('BINARYEN_CORES', DEFAULT_BINARYEN_CORES);

const ENCODED_RUSTFLAGS = [
  '--cfg',
  'getrandom_backend="wasm_js"',
  '-C',
  'target-feature=+bulk-memory,+simd128',
  `--remap-path-prefix=${HOME_DIR}=/build`,
  `--remap-path-prefix=${RUSTUP_HOME}=/rustup`,
  `--remap-path-prefix=${CARGO_HOME}=/cargo`,
  `--remap-path-prefix=${REPO_ROOT}=.`,
].join('\x1f');

const buildEnv: NodeJS.ProcessEnv = {
  ...process.env,
  CARGO_ENCODED_RUSTFLAGS: ENCODED_RUSTFLAGS,
  BINARYEN_CORES,
};
delete buildEnv.RUSTFLAGS;

function runTool(cmd: string, args: readonly string[]): void {
  execFileSync(cmd, [...args], {
    cwd: REPO_ROOT,
    env: buildEnv,
    stdio: 'inherit',
  });
}

function writeCompressedSidecars(filePaths: readonly string[]): void {
  for (const filePath of filePaths) {
    const raw = fs.readFileSync(filePath);
    const gzipped = zlib.gzipSync(raw, { level: GZIP_LEVEL });
    fs.writeFileSync(`${filePath}.gz`, gzipped);
    const brotlied = zlib.brotliCompressSync(raw, {
      params: { [zlib.constants.BROTLI_PARAM_QUALITY]: BROTLI_QUALITY },
    });
    fs.writeFileSync(`${filePath}.br`, brotlied);
  }
}

function optimizeAndStripWasm(wasmPath: string): void {
  runTool('wasm-opt', [...WASM_OPT_FLAGS, wasmPath, '-o', wasmPath]);
  runTool('wasm-strip', [wasmPath]);
}

function packEmbedBundle(): void {
  const wasmReleaseDir = path.join(CARGO_TARGET_DIR, 'wasm32-unknown-unknown', 'wasm-release');
  const embedOutDir = path.join(REPO_ROOT, 'examples', 'web_embedding', 'pkg');
  runTool('wasm-bindgen', [
    '--target',
    'web',
    '--out-dir',
    embedOutDir,
    path.join(wasmReleaseDir, 'tonband_wasm.wasm'),
  ]);
  const embedWasmPath = path.join(embedOutDir, 'tonband_wasm_bg.wasm');
  optimizeAndStripWasm(embedWasmPath);
  writeCompressedSidecars([embedWasmPath, path.join(embedOutDir, 'tonband_wasm.js')]);
  runTool(process.execPath, [path.join(REPO_ROOT, 'scripts', 'finalize_tonband_wasm_pkg.mjs')]);
}

if (mode === 'fast') {
  runTool('cargo', [
    'build',
    '--target',
    'wasm32-unknown-unknown',
    '--profile',
    'wasm-fast',
    '-j',
    CARGO_JOBS,
    '-p',
    'tonband-wasm',
  ]);
  runTool('cargo', [
    'build',
    '--target',
    'wasm32-unknown-unknown',
    '--profile',
    'wasm-fast',
    '-j',
    CARGO_JOBS,
    '-p',
    'tona-studio-wasm',
  ]);

  const outPkgDir = path.join(REPO_ROOT, 'tona', 'web', 'pkg');
  const wasmFastDir = path.join(CARGO_TARGET_DIR, 'wasm32-unknown-unknown', 'wasm-fast');
  runTool('wasm-bindgen', [
    '--target',
    'no-modules',
    '--no-modules-global',
    'tonband_wasm_bindgen',
    '--out-dir',
    outPkgDir,
    path.join(wasmFastDir, 'tonband_wasm.wasm'),
  ]);
  runTool('wasm-bindgen', [
    '--target',
    'no-modules',
    '--out-dir',
    outPkgDir,
    path.join(wasmFastDir, 'tona_studio_wasm.wasm'),
  ]);

  fs.appendFileSync(
    path.join(outPkgDir, 'tonband_wasm.js'),
    '\nglobalThis.tonband_wasm_bindgen = tonband_wasm_bindgen;\n',
    'utf8',
  );
  fs.appendFileSync(
    path.join(outPkgDir, 'tona_studio_wasm.js'),
    '\nglobalThis.wasm_bindgen = wasm_bindgen;\n',
    'utf8',
  );

  if (fs.existsSync(outPkgDir)) {
    for (const name of fs.readdirSync(outPkgDir)) {
      if (name.endsWith('.gz') || name.endsWith('.br')) {
        fs.rmSync(path.join(outPkgDir, name), { force: true });
      }
    }
  }
} else if (mode === 'embed-pack') {
  packEmbedBundle();
} else if (mode === 'embed') {
  runTool('wasm-opt', ['--version']);
  runTool('wasm-strip', ['--version']);
  runTool('cargo', [
    'build',
    '--target',
    'wasm32-unknown-unknown',
    '--profile',
    'wasm-release',
    ...FAT_LTO_CONFIG_ARGS,
    '-j',
    CARGO_JOBS,
    '-p',
    'tonband-wasm',
  ]);
  packEmbedBundle();
} else {
  // mode === 'release'
  runTool('wasm-opt', ['--version']);
  runTool('wasm-strip', ['--version']);
  runTool('cargo', [
    'build',
    '--target',
    'wasm32-unknown-unknown',
    '--profile',
    'wasm-release',
    ...FAT_LTO_CONFIG_ARGS,
    '-j',
    CARGO_JOBS,
    '-p',
    'tonband-wasm',
  ]);
  runTool('cargo', [
    'build',
    '--target',
    'wasm32-unknown-unknown',
    '--profile',
    'wasm-release',
    ...FAT_LTO_CONFIG_ARGS,
    '-j',
    CARGO_JOBS,
    '-p',
    'tona-studio-wasm',
  ]);

  const outPkgDir = path.join(REPO_ROOT, 'tona', 'web', 'pkg');
  const wasmReleaseDir = path.join(CARGO_TARGET_DIR, 'wasm32-unknown-unknown', 'wasm-release');
  runTool('wasm-bindgen', [
    '--target',
    'no-modules',
    '--no-modules-global',
    'tonband_wasm_bindgen',
    '--out-dir',
    outPkgDir,
    path.join(wasmReleaseDir, 'tonband_wasm.wasm'),
  ]);
  runTool('wasm-bindgen', [
    '--target',
    'no-modules',
    '--out-dir',
    outPkgDir,
    path.join(wasmReleaseDir, 'tona_studio_wasm.wasm'),
  ]);

  const tonbandWasmOut = path.join(outPkgDir, 'tonband_wasm_bg.wasm');
  const studioWasmOut = path.join(outPkgDir, 'tona_studio_wasm_bg.wasm');
  const tonbandJsOut = path.join(outPkgDir, 'tonband_wasm.js');
  const studioJsOut = path.join(outPkgDir, 'tona_studio_wasm.js');
  optimizeAndStripWasm(tonbandWasmOut);
  optimizeAndStripWasm(studioWasmOut);

  fs.appendFileSync(
    tonbandJsOut,
    '\nglobalThis.tonband_wasm_bindgen = tonband_wasm_bindgen;\n',
    'utf8',
  );
  fs.appendFileSync(
    studioJsOut,
    '\nglobalThis.wasm_bindgen = wasm_bindgen;\n',
    'utf8',
  );

  if (nonEmptyEnv('TONA_SKIP_WASM_GZIP', '0') !== '1') {
    writeCompressedSidecars([tonbandWasmOut, studioWasmOut, tonbandJsOut, studioJsOut]);
  }
  if (nonEmptyEnv('TONA_SKIP_EMBED_PACK', '0') !== '1') {
    packEmbedBundle();
  }
}
