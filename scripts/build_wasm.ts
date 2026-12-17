// Cross-platform WebAssembly studio & SDK builder for all `npm run build:wasm*` scripts.
// Runs identically on Windows (`cmd.exe` / PowerShell), macOS, and Linux without POSIX shell
// env prefixes, external `gzip`, `rm -f` globs, or experimental Node `--strip-types`.
// Invoked via `typescript.transpileModule` in `package.json` with `--mode <release|fast|embed|embed-pack>`.

import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  appendFileSync,
  copyFileSync,
  existsSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import * as os from "node:os";
import * as path from "node:path";
import { brotliCompressSync, constants as zlibConstants, gzipSync } from "node:zlib";

type BuildMode = "release" | "fast" | "embed" | "embed-pack";

const VALID_MODES: readonly BuildMode[] = [
  "release",
  "fast",
  "embed",
  "embed-pack",
];

const CARGO_BIN = "cargo";
const WASM_BINDGEN_BIN = "wasm-bindgen";
const WASM_OPT_BIN = "wasm-opt";
const WASM_STRIP_BIN = "wasm-strip";
const WASM_TARGET = "wasm32-unknown-unknown";
const WASM_RELEASE_PROFILE = "wasm-release";
const WASM_FAST_PROFILE = "wasm-fast";
const RELEASE_FAT_LTO_CFG = 'profile.wasm-release.lto="fat"';
const RELEASE_SINGLE_CGU_CFG = "profile.wasm-release.codegen-units=1";

const DEFAULT_BUILD_JOBS = "4";
const DEFAULT_BINARYEN_CORES = "4";
const DEFAULT_RUSTUP_DIR = ".rustup";
const DEFAULT_CARGO_DIR = ".cargo";
const DEFAULT_TARGET_DIR = "target";
const ENV_CARGO_BUILD_JOBS = "CARGO_BUILD_JOBS";
const ENV_CARGO_TARGET_DIR = "CARGO_TARGET_DIR";
const ENV_BINARYEN_CORES = "BINARYEN_CORES";
const ENV_RUSTUP_HOME = "RUSTUP_HOME";
const ENV_CARGO_HOME = "CARGO_HOME";
const ENV_SKIP_WASM_GZIP = "TONA_SKIP_WASM_GZIP";
const ENV_SKIP_EMBED_PACK = "TONA_SKIP_EMBED_PACK";
const FLAG_MODE = "--mode";
const FLAG_MODE_PREFIX = "--mode=";
const FLAG_DRY_RUN = "--dry-run";
const FLAG_ENABLED_VALUE = "1";
const ENCODED_RUSTFLAGS_SEP = "\x1f";
const GZIP_EXT = ".gz";
const BROTLI_EXT = ".br";
const GZIP_MAX_LEVEL = 9;
const BROTLI_QUALITY = 9;

const TONBAND_WASM_CRATE = "tonband-wasm";
const TONA_STUDIO_WASM_CRATE = "tona-studio-wasm";
const TONBAND_WASM_ARTIFACT = "tonband_wasm.wasm";
const TONA_STUDIO_WASM_ARTIFACT = "tona_studio_wasm.wasm";
const TONBAND_WASM_BG = "tonband_wasm_bg.wasm";
const TONA_STUDIO_WASM_BG = "tona_studio_wasm_bg.wasm";
const TONBAND_WASM_JS = "tonband_wasm.js";
const TONA_STUDIO_WASM_JS = "tona_studio_wasm.js";
const BINDGEN_TARGET_NO_MODULES = "no-modules";
const BINDGEN_TARGET_WEB = "web";
const TONBAND_BINDGEN_GLOBAL = "tonband_wasm_bindgen";
const FINALIZE_SCRIPT_REL = path.join("scripts", "finalize_tonband_wasm_pkg.mjs");

const WASM_OPT_FLAGS: readonly string[] = [
  "-Oz",
  "--converge",
  "--low-memory-unused",
  "--enable-reference-types",
  "--enable-multivalue",
  "--enable-bulk-memory",
  "--enable-simd",
  "--enable-mutable-globals",
  "--enable-nontrapping-float-to-int",
  "--enable-sign-ext",
  "--strip-debug",
];

const TONBAND_GLOBAL_EXPORT_FOOTER = `
globalThis.tonband_wasm_bindgen = tonband_wasm_bindgen;
`;

const TONA_STUDIO_GLOBAL_EXPORT_FOOTER = `
globalThis.wasm_bindgen = wasm_bindgen;
`;

interface WasmBuildPlan {
  readonly mode: BuildMode;
  readonly repoRoot: string;
  readonly targetDir: string;
  readonly dawOutDir: string;
  readonly embedOutDir: string;
  readonly profile: string;
  readonly rustflagsArgs: readonly string[];
  readonly buildJobs: string;
  readonly binaryenCores: string;
  readonly skipGzip: boolean;
  readonly skipEmbedPack: boolean;
  readonly crates: readonly string[];
  readonly wasmOptFlags: readonly string[];
}

interface OptimizedWasmCache {
  readonly rawSha256: string;
  readonly optimizedPath: string;
}

function nonEmptyEnv(name: string, fallback: string): string {
  const raw = process.env[name];
  if (raw === undefined) {
    return fallback;
  }
  const trimmed = raw.trim();
  return trimmed.length > 0 ? trimmed : fallback;
}

function isValidMode(candidate: string): candidate is BuildMode {
  return (VALID_MODES as readonly string[]).includes(candidate);
}

function parseCliArgs(argv: readonly string[]): {
  readonly mode: BuildMode;
  readonly dryRun: boolean;
} {
  let mode: BuildMode | null = null;
  let dryRun = false;
  for (let i = 0; i < argv.length; i += 1) {
    const token = argv[i];
    if (token === FLAG_DRY_RUN) {
      dryRun = true;
    } else if (token === FLAG_MODE) {
      const value = argv[i + 1];
      if (value === undefined || !isValidMode(value)) {
        throw new Error(
          `Expected one of ${VALID_MODES.join("|")} after ${FLAG_MODE}, got ${String(value)}`,
        );
      }
      mode = value;
      i += 1;
    } else if (token.startsWith(FLAG_MODE_PREFIX)) {
      const value = token.slice(FLAG_MODE_PREFIX.length);
      if (!isValidMode(value)) {
        throw new Error(
          `Expected one of ${VALID_MODES.join("|")} for ${FLAG_MODE}, got ${value}`,
        );
      }
      mode = value;
    }
  }
  if (mode === null) {
    throw new Error(`Missing required ${FLAG_MODE} <${VALID_MODES.join("|")}>`);
  }
  return { mode, dryRun };
}

function cratesForMode(mode: BuildMode): readonly string[] {
  switch (mode) {
    case "release":
    case "fast":
      return [TONBAND_WASM_CRATE, TONA_STUDIO_WASM_CRATE];
    case "embed":
      return [TONBAND_WASM_CRATE];
    case "embed-pack":
      return [];
  }
}

function buildPlan(repoRoot: string, mode: BuildMode): WasmBuildPlan {
  const homeDir = os.homedir();
  const rustupHome = nonEmptyEnv(
    ENV_RUSTUP_HOME,
    path.join(homeDir, DEFAULT_RUSTUP_DIR),
  );
  const cargoHome = nonEmptyEnv(
    ENV_CARGO_HOME,
    path.join(homeDir, DEFAULT_CARGO_DIR),
  );
  const rawTargetDir = nonEmptyEnv(ENV_CARGO_TARGET_DIR, DEFAULT_TARGET_DIR);
  const targetDir = path.isAbsolute(rawTargetDir)
    ? rawTargetDir
    : path.resolve(repoRoot, rawTargetDir);
  const buildJobs = nonEmptyEnv(ENV_CARGO_BUILD_JOBS, DEFAULT_BUILD_JOBS);
  const binaryenCores = nonEmptyEnv(ENV_BINARYEN_CORES, DEFAULT_BINARYEN_CORES);
  const skipGzip = nonEmptyEnv(ENV_SKIP_WASM_GZIP, "0") === FLAG_ENABLED_VALUE;
  const skipEmbedPack =
    nonEmptyEnv(ENV_SKIP_EMBED_PACK, "0") === FLAG_ENABLED_VALUE;
  const profile = mode === "fast" ? WASM_FAST_PROFILE : WASM_RELEASE_PROFILE;
  const rustflagsArgs: readonly string[] = [
    "--cfg",
    'getrandom_backend="wasm_js"',
    "-C",
    "target-feature=+bulk-memory,+simd128",
    `--remap-path-prefix=${homeDir}=/build`,
    `--remap-path-prefix=${rustupHome}=/rustup`,
    `--remap-path-prefix=${cargoHome}=/cargo`,
    `--remap-path-prefix=${repoRoot}=.`,
  ];

  return {
    mode,
    repoRoot,
    targetDir,
    dawOutDir: path.join(repoRoot, "tona", "web", "pkg"),
    embedOutDir: path.join(repoRoot, "examples", "web_embedding", "pkg"),
    profile,
    rustflagsArgs,
    buildJobs,
    binaryenCores,
    skipGzip,
    skipEmbedPack,
    crates: cratesForMode(mode),
    wasmOptFlags: mode === "fast" ? [] : WASM_OPT_FLAGS,
  };
}

function sha256File(filePath: string): string {
  return createHash("sha256").update(readFileSync(filePath)).digest("hex");
}

function writeCompressedSidecars(filePath: string): void {
  const raw = readFileSync(filePath);
  writeFileSync(`${filePath}${GZIP_EXT}`, gzipSync(raw, { level: GZIP_MAX_LEVEL }));
  writeFileSync(
    `${filePath}${BROTLI_EXT}`,
    brotliCompressSync(raw, {
      params: { [zlibConstants.BROTLI_PARAM_QUALITY]: BROTLI_QUALITY },
    }),
  );
}

function verifyReleaseTools(repoRoot: string): void {
  execFileSync(WASM_OPT_BIN, ["--version"], {
    cwd: repoRoot,
    stdio: "inherit",
  });
  execFileSync(WASM_STRIP_BIN, ["--version"], {
    cwd: repoRoot,
    stdio: "inherit",
  });
}

function buildCargoCrates(plan: WasmBuildPlan, fatLto: boolean): void {
  const cargoEnv: NodeJS.ProcessEnv = {
    ...process.env,
    CARGO_ENCODED_RUSTFLAGS: plan.rustflagsArgs.join(ENCODED_RUSTFLAGS_SEP),
  };
  delete cargoEnv["RUSTFLAGS"];

  // Separate Cargo invocations keep `tonband-wasm`'s lean `symphonia-web` feature set
  // isolated from `tona-studio-wasm`'s extra features (avoiding workspace feature unification).
  for (const crateName of plan.crates) {
    const args: string[] = [
      "build",
      "--target",
      WASM_TARGET,
      "--profile",
      plan.profile,
    ];
    if (fatLto) {
      args.push(
        "--config",
        RELEASE_FAT_LTO_CFG,
        "--config",
        RELEASE_SINGLE_CGU_CFG,
      );
    }
    args.push("-j", plan.buildJobs, "-p", crateName);
    execFileSync(CARGO_BIN, args, {
      cwd: plan.repoRoot,
      env: cargoEnv,
      stdio: "inherit",
    });
  }
}

function optimizeAndStripWasm(plan: WasmBuildPlan, wasmPath: string): void {
  const optEnv: NodeJS.ProcessEnv = {
    ...process.env,
    BINARYEN_CORES: plan.binaryenCores,
  };
  execFileSync(
    WASM_OPT_BIN,
    [...plan.wasmOptFlags, wasmPath, "-o", wasmPath],
    {
      cwd: plan.repoRoot,
      env: optEnv,
      stdio: "inherit",
    },
  );
  execFileSync(WASM_STRIP_BIN, [wasmPath], {
    cwd: plan.repoRoot,
    stdio: "inherit",
  });
}

function bindgenDawBundles(plan: WasmBuildPlan): void {
  const profileDir = path.join(plan.targetDir, WASM_TARGET, plan.profile);
  execFileSync(
    WASM_BINDGEN_BIN,
    [
      "--target",
      BINDGEN_TARGET_NO_MODULES,
      "--no-modules-global",
      TONBAND_BINDGEN_GLOBAL,
      "--out-dir",
      plan.dawOutDir,
      path.join(profileDir, TONBAND_WASM_ARTIFACT),
    ],
    { cwd: plan.repoRoot, stdio: "inherit" },
  );
  execFileSync(
    WASM_BINDGEN_BIN,
    [
      "--target",
      BINDGEN_TARGET_NO_MODULES,
      "--out-dir",
      plan.dawOutDir,
      path.join(profileDir, TONA_STUDIO_WASM_ARTIFACT),
    ],
    { cwd: plan.repoRoot, stdio: "inherit" },
  );
}

function appendDawGlobalExports(dawOutDir: string): void {
  appendFileSync(
    path.join(dawOutDir, TONBAND_WASM_JS),
    TONBAND_GLOBAL_EXPORT_FOOTER,
    "utf8",
  );
  appendFileSync(
    path.join(dawOutDir, TONA_STUDIO_WASM_JS),
    TONA_STUDIO_GLOBAL_EXPORT_FOOTER,
    "utf8",
  );
}

function packEmbedBundle(
  plan: WasmBuildPlan,
  cachedTonband: OptimizedWasmCache | null,
): void {
  const releaseDir = path.join(
    plan.targetDir,
    WASM_TARGET,
    WASM_RELEASE_PROFILE,
  );
  execFileSync(
    WASM_BINDGEN_BIN,
    [
      "--target",
      BINDGEN_TARGET_WEB,
      "--out-dir",
      plan.embedOutDir,
      path.join(releaseDir, TONBAND_WASM_ARTIFACT),
    ],
    { cwd: plan.repoRoot, stdio: "inherit" },
  );

  const embedBgPath = path.join(plan.embedOutDir, TONBAND_WASM_BG);
  let reusedSidecars = false;
  if (
    cachedTonband !== null &&
    existsSync(cachedTonband.optimizedPath) &&
    sha256File(embedBgPath) === cachedTonband.rawSha256
  ) {
    copyFileSync(cachedTonband.optimizedPath, embedBgPath);
    const cachedGz = `${cachedTonband.optimizedPath}${GZIP_EXT}`;
    const cachedBr = `${cachedTonband.optimizedPath}${BROTLI_EXT}`;
    if (!plan.skipGzip && existsSync(cachedGz) && existsSync(cachedBr)) {
      copyFileSync(cachedGz, `${embedBgPath}${GZIP_EXT}`);
      copyFileSync(cachedBr, `${embedBgPath}${BROTLI_EXT}`);
      reusedSidecars = true;
    }
    process.stdout.write(
      "Reused wasm-opt output for examples/web_embedding/pkg/tonband_wasm_bg.wasm (identical raw wasm-bindgen bytes)\n",
    );
  } else {
    optimizeAndStripWasm(plan, embedBgPath);
  }

  if (!plan.skipGzip) {
    if (!reusedSidecars) {
      writeCompressedSidecars(embedBgPath);
    }
    writeCompressedSidecars(path.join(plan.embedOutDir, TONBAND_WASM_JS));
  }
  execFileSync(
    process.execPath,
    [path.join(plan.repoRoot, FINALIZE_SCRIPT_REL)],
    { cwd: plan.repoRoot, stdio: "inherit" },
  );
}

function run(): void {
  const { mode, dryRun } = parseCliArgs(process.argv.slice(1));
  const repoRoot = path.resolve(__dirname, "..");
  const plan = buildPlan(repoRoot, mode);
  if (dryRun) {
    process.stdout.write(`${JSON.stringify(plan)}\n`);
    return;
  }

  switch (plan.mode) {
    case "fast": {
      buildCargoCrates(plan, false);
      bindgenDawBundles(plan);
      appendDawGlobalExports(plan.dawOutDir);
      if (existsSync(plan.dawOutDir)) {
        for (const entry of readdirSync(plan.dawOutDir)) {
          if (entry.endsWith(GZIP_EXT) || entry.endsWith(BROTLI_EXT)) {
            rmSync(path.join(plan.dawOutDir, entry), { force: true });
          }
        }
      }
      break;
    }
    case "release": {
      verifyReleaseTools(plan.repoRoot);
      buildCargoCrates(plan, true);
      bindgenDawBundles(plan);
      const tonbandBgPath = path.join(plan.dawOutDir, TONBAND_WASM_BG);
      const studioBgPath = path.join(plan.dawOutDir, TONA_STUDIO_WASM_BG);
      const rawTonbandSha256 = sha256File(tonbandBgPath);
      optimizeAndStripWasm(plan, tonbandBgPath);
      optimizeAndStripWasm(plan, studioBgPath);
      appendDawGlobalExports(plan.dawOutDir);
      if (!plan.skipGzip) {
        writeCompressedSidecars(tonbandBgPath);
        writeCompressedSidecars(studioBgPath);
        writeCompressedSidecars(path.join(plan.dawOutDir, TONBAND_WASM_JS));
        writeCompressedSidecars(path.join(plan.dawOutDir, TONA_STUDIO_WASM_JS));
      }
      if (!plan.skipEmbedPack) {
        packEmbedBundle(plan, {
          rawSha256: rawTonbandSha256,
          optimizedPath: tonbandBgPath,
        });
      }
      break;
    }
    case "embed": {
      verifyReleaseTools(plan.repoRoot);
      buildCargoCrates(plan, true);
      packEmbedBundle(plan, null);
      break;
    }
    case "embed-pack": {
      verifyReleaseTools(plan.repoRoot);
      packEmbedBundle(plan, null);
      break;
    }
  }
}

run();
