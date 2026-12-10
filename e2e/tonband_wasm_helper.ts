import type { Page } from '@playwright/test';

export interface TonbandWasmAudioRuntime {
  load_script(code: string): string;
  set_playing(playing: boolean): void;
  set_node_parameter(nodeId: string, param: string, value: number): boolean;
  seek_to_beat_warm(beat: number, warmupSec: number): void;
  render_interleaved_block(frames: number): Float32Array;
  capture_telemetry_json(): string;
}

export type TonbandWasmBindgen = ((wasmUrl: string) => Promise<unknown>) & {
  WasmAudioRuntime: new (sampleRate: number) => TonbandWasmAudioRuntime;
};

export interface TonbandWasmGlobalScope {
  tonband_wasm_bindgen?: TonbandWasmBindgen;
}

const TONBAND_WASM_JS_URL = '/pkg/tonband_wasm.js';

/**
 * Ensures `/pkg/tonband_wasm.js` is attached to `globalThis.tonband_wasm_bindgen`
 * via a CSP-compliant same-origin `<script src>` tag (no `eval`).
 */
export async function ensureTonbandWasmScriptLoaded(page: Page): Promise<void> {
  await page.evaluate(async (scriptUrl: string) => {
    const scope = globalThis as unknown as TonbandWasmGlobalScope;
    if (scope.tonband_wasm_bindgen) {
      return;
    }
    await new Promise<void>((resolve, reject) => {
      const existing = document.querySelector(`script[src="${scriptUrl}"]`);
      if (existing) {
        const deadline = Date.now() + 15_000;
        const poll = (): void => {
          if (scope.tonband_wasm_bindgen) {
            resolve();
          } else if (Date.now() > deadline) {
            reject(new Error(`Timed out waiting for ${scriptUrl}`));
          } else {
            globalThis.setTimeout(poll, 25);
          }
        };
        poll();
        return;
      }
      const script = document.createElement('script');
      script.src = scriptUrl;
      script.onload = () => resolve();
      script.onerror = () => reject(new Error(`Failed to load ${scriptUrl}`));
      document.head.appendChild(script);
    });
  }, TONBAND_WASM_JS_URL);
}
