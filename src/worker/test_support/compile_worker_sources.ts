import { execFileSync } from 'node:child_process';
import { createRequire } from 'node:module';

const WORKER_TSCONFIG = 'tsconfig.worker.json';
const TSC_CLI_MODULE = 'typescript/bin/tsc';

/**
 * Compiles the web worker sources (`tsconfig.worker.json`) into `outDir`.
 *
 * Runs the repository's own TypeScript CLI through the current Node binary instead of `npx`,
 * which is a `.cmd` shim on Windows and cannot be spawned without a shell.
 */
export function compileWorkerSources(repoRoot: string, outDir: string): void {
  const tscCli = createRequire(import.meta.url).resolve(TSC_CLI_MODULE);
  execFileSync(process.execPath, [tscCli, '-p', WORKER_TSCONFIG, '--outDir', outDir], {
    cwd: repoRoot,
    stdio: 'pipe',
  });
}
