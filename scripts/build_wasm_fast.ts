// Cross-platform fast WebAssembly studio bundle builder (`npm run build:wasm:fast`).
// Runs identically on Windows (`cmd.exe` / PowerShell), macOS, and Linux without
// POSIX shell env assignments, `rm -f` globs, or experimental Node `--strip-types`.

import { execFileSync } from "node:child_process";
import { appendFileSync, existsSync, readdirSync, rmSync } from "node:fs";
import * as os from "node:os";
import * as path from "node:path";

const CARGO_BIN = "cargo";
const WASM_BINDGEN_BIN = "wasm-bindgen";
const WASM_TARGET = "wasm32-unknown-unknown";
const WASM_FAST_PROFILE = "wasm-fast";
const DEFAULT_BUILD_JOBS = "4";
const CARGO_BUILD_JOBS_ENV = "CARGO_BUILD_JOBS";
const RUSTUP_HOME_ENV = "RUSTUP_HOME";
const CARGO_HOME_ENV = "CARGO_HOME";
const DEFAULT_RUSTUP_DIR = ".rustup";
const DEFAULT_CARGO_DIR = ".cargo";
const DRY_RUN_FLAG = "--dry-run";
const GZIP_EXT = ".gz";

const TONBAND_WASM_CRATE = "tonband-wasm";
const TONA_STUDIO_WASM_CRATE = "tona-studio-wasm";
const TONBAND_WASM_ARTIFACT = "tonband_wasm.wasm";
const TONA_STUDIO_WASM_ARTIFACT = "tona_studio_wasm.wasm";
const TONBAND_WASM_JS = "tonband_wasm.js";
const TONA_STUDIO_WASM_JS = "tona_studio_wasm.js";
const NO_MODULES_TARGET = "no-modules";
const TONBAND_BINDGEN_GLOBAL = "tonband_wasm_bindgen";

const TONBAND_GLOBAL_EXPORT_FOOTER = `
globalThis.tonband_wasm_bindgen = tonband_wasm_bindgen;
`;

const TONA_STUDIO_GLOBAL_EXPORT_FOOTER = `
globalThis.wasm_bindgen = wasm_bindgen;
`;

interface FastWasmBuildPlan {
  readonly repoRoot: string;
  readonly outDir: string;
  readonly rustflags: string;
  readonly buildJobs: string;
  readonly crates: readonly string[];
}

function buildPlan(repoRoot: string): FastWasmBuildPlan {
  const homeDir = os.homedir();
  const rustupHome =
    process.env[RUSTUP_HOME_ENV] ?? path.join(homeDir, DEFAULT_RUSTUP_DIR);
  const cargoHome =
    process.env[CARGO_HOME_ENV] ?? path.join(homeDir, DEFAULT_CARGO_DIR);
  const buildJobs = process.env[CARGO_BUILD_JOBS_ENV] ?? DEFAULT_BUILD_JOBS;
  const rustflags = [
    '--cfg getrandom_backend="wasm_js"',
    "-C target-feature=+bulk-memory,+simd128",
    `--remap-path-prefix=${homeDir}=/build`,
    `--remap-path-prefix=${rustupHome}=/rustup`,
    `--remap-path-prefix=${cargoHome}=/cargo`,
    `--remap-path-prefix=${repoRoot}=.`,
  ].join(" ");

  return {
    repoRoot,
    outDir: path.join(repoRoot, "tona", "web", "pkg"),
    rustflags,
    buildJobs,
    crates: [TONBAND_WASM_CRATE, TONA_STUDIO_WASM_CRATE],
  };
}

function runFastWasmBuild(): void {
  const repoRoot = path.resolve(__dirname, "..");
  const plan = buildPlan(repoRoot);
  if (process.argv.includes(DRY_RUN_FLAG)) {
    process.stdout.write(`${JSON.stringify(plan)}\n`);
    return;
  }

  const cargoEnv: NodeJS.ProcessEnv = {
    ...process.env,
    RUSTFLAGS: plan.rustflags,
  };

  for (const crateName of plan.crates) {
    execFileSync(
      CARGO_BIN,
      [
        "build",
        "--target",
        WASM_TARGET,
        "--profile",
        WASM_FAST_PROFILE,
        "-j",
        plan.buildJobs,
        "-p",
        crateName,
      ],
      { cwd: plan.repoRoot, env: cargoEnv, stdio: "inherit" },
    );
  }

  const wasmFastDir = path.join(
    plan.repoRoot,
    "target",
    WASM_TARGET,
    WASM_FAST_PROFILE,
  );
  execFileSync(
    WASM_BINDGEN_BIN,
    [
      "--target",
      NO_MODULES_TARGET,
      "--no-modules-global",
      TONBAND_BINDGEN_GLOBAL,
      "--out-dir",
      plan.outDir,
      path.join(wasmFastDir, TONBAND_WASM_ARTIFACT),
    ],
    { cwd: plan.repoRoot, stdio: "inherit" },
  );
  execFileSync(
    WASM_BINDGEN_BIN,
    [
      "--target",
      NO_MODULES_TARGET,
      "--out-dir",
      plan.outDir,
      path.join(wasmFastDir, TONA_STUDIO_WASM_ARTIFACT),
    ],
    { cwd: plan.repoRoot, stdio: "inherit" },
  );

  appendFileSync(
    path.join(plan.outDir, TONBAND_WASM_JS),
    TONBAND_GLOBAL_EXPORT_FOOTER,
    "utf8",
  );
  appendFileSync(
    path.join(plan.outDir, TONA_STUDIO_WASM_JS),
    TONA_STUDIO_GLOBAL_EXPORT_FOOTER,
    "utf8",
  );

  if (existsSync(plan.outDir)) {
    for (const entry of readdirSync(plan.outDir)) {
      if (entry.endsWith(GZIP_EXT)) {
        rmSync(path.join(plan.outDir, entry), { force: true });
      }
    }
  }
}

runFastWasmBuild();
