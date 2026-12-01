import { test, expect } from '@playwright/test';
import { spawn, type ChildProcess } from 'child_process';
import * as fs from 'fs';
import * as path from 'path';

let PORT = 8099;
let BASE_URL = process.env.TONA_STUDIO_URL ?? `http://127.0.0.1:${PORT}`;

let serverProcess: ChildProcess | null = null;
let tempStorageDir = '';

async function ensureLiveStudioServer(): Promise<void> {
  try {
    const res = await fetch(`${BASE_URL}/api/health`);
    if (res.ok) return;
  } catch (err) {
    console.debug('Server health check pending:', err);
  }

  const repoRoot = path.resolve(__dirname, '..');
  const targetDir = process.env.CARGO_TARGET_DIR ?? path.join(repoRoot, 'target');
  const binPath = path.join(targetDir, 'debug', 'tona-server');
  const buildWebDir = path.join(repoRoot, 'tona', 'build', 'web');
  const webDir = fs.existsSync(buildWebDir)
    ? buildWebDir
    : path.join(repoRoot, 'tona', 'web');

  tempStorageDir = path.join(targetDir, `e2e_reverse_${PORT}_${Date.now()}`);
  fs.mkdirSync(tempStorageDir, { recursive: true });

  serverProcess = spawn(
    binPath,
    [
      '--host', '127.0.0.1',
      '--port', String(PORT),
      '--storage-dir', tempStorageDir,
      '--static-dir', webDir,
    ],
    {
      cwd: repoRoot,
      stdio: 'ignore',
      detached: true,
    },
  );

  const deadline = Date.now() + 15_000;
  while (Date.now() < deadline) {
    try {
      const res = await fetch(`${BASE_URL}/api/health`);
      if (res.ok) return;
    } catch (err) {
      console.debug('Waiting for server:', err);
    }
    await new Promise((r) => setTimeout(r, 150));
  }
}

test.describe('M10.3: Cross-boundary  sampler playback', () => {
  test.beforeAll(async () => {
    await ensureLiveStudioServer();
  });

  test.afterAll(async () => {
    if (serverProcess?.pid) {
      try {
        process.kill(-serverProcess.pid, 'SIGTERM');
      } catch (err) {
        console.warn('Server stop warning:', err);
      }
      serverProcess = null;
    }
    if (tempStorageDir && fs.existsSync(tempStorageDir)) {
      fs.rmSync(tempStorageDir, { recursive: true, force: true });
    }
  });

  test('Cross-boundary  audio DSP parity', async ({ page }) => {
    await page.goto(BASE_URL, { waitUntil: 'load', timeout: 30_000 });

    const result = await page.evaluate(async () => {
      if ((0, eval)('typeof tonband_wasm_bindgen') === 'undefined') {
        await new Promise<void>((resolve, reject) => {
          const s = document.createElement('script');
          s.src = '/pkg/tonband_wasm.js';
          s.onload = () => resolve();
          s.onerror = () => reject(new Error('Failed to load WASM js'));
          document.head.appendChild(s);
        });
      }
      const bg = (0, eval)('tonband_wasm_bindgen');
      await bg('/pkg/tonband_wasm_bg.wasm');

      const sr = 48000;
      
      const scriptNoLoop = `
bpm: 120
automix: off
mastering: #raw
chop = Sample("drum_break_120bpm.wav").reverse()
chop > out

#main 4beats {
    chop [_ _ _ _  _ _ _ _  _ _ _ _  0 _ _ _]
}

song {
    1..3 #main
}
`;
      const rtNoLoop = new bg.WasmAudioRuntime(sr);
      rtNoLoop.load_script(scriptNoLoop);
      rtNoLoop.set_playing(true);

      const framesPerBeat = sr / 2;
      const blockSize = 128;
      
      const noLoopAudio = [];
      for (let b = 0; b < (framesPerBeat * 8) / blockSize; b++) {
        const out = rtNoLoop.render_interleaved_block(blockSize);
        for (let i = 0; i < out.length; i += 2) {
          noLoopAudio.push(out[i]);
        }
      }

      const scriptLoop = `
bpm: 120
automix: off
mastering: #raw
chop = Sample("drum_break_120bpm.wav").reverse()
chop > out

#main 4beats {
    chop [_ _ _ _  _ _ _ _  _ _ _ _  0 _ _ _]
}

song {
    loop 1..2
    1..2 #main
}
`;
      const rtLoop = new bg.WasmAudioRuntime(sr);
      rtLoop.load_script(scriptLoop);
      rtLoop.set_playing(true);

      const loopAudioRound1 = [];
      const loopAudioRound2 = [];
      
      for (let b = 0; b < (framesPerBeat * 4) / blockSize; b++) {
        const out = rtLoop.render_interleaved_block(blockSize);
        for (let i = 0; i < out.length; i += 2) {
          loopAudioRound1.push(out[i]);
        }
      }
      for (let b = 0; b < (framesPerBeat * 4) / blockSize; b++) {
        const out = rtLoop.render_interleaved_block(blockSize);
        for (let i = 0; i < out.length; i += 2) {
          loopAudioRound2.push(out[i]);
        }
      }

      let noLoopBeat4_5Energy = 0;
      let loopRound2Beat0_1Energy = 0;
      let diffEnergy = 0;

      const beatFrames = framesPerBeat;
      for (let i = 0; i < beatFrames; i++) {
        const nl = noLoopAudio[beatFrames * 4 + i];
        const lr2 = loopAudioRound2[i];
        noLoopBeat4_5Energy += nl * nl;
        loopRound2Beat0_1Energy += lr2 * lr2;
        const diff = nl - lr2;
        diffEnergy += diff * diff;
      }

      const perBeatNoLoop = [];
      for (let beat = 0; beat < 8; beat++) {
        let e = 0;
        for(let i = 0; i < beatFrames; i++) {
            let s = noLoopAudio[beat * beatFrames + i]; e += s*s;
        }
        perBeatNoLoop.push(e);
      }
      const perBeatLoop1 = [];
      const perBeatLoop2 = [];
      for (let beat = 0; beat < 4; beat++) {
        let e1 = 0; let e2 = 0;
        for(let i = 0; i < beatFrames; i++) {
            let s1 = loopAudioRound1[beat * beatFrames + i]; e1 += s1*s1;
            let s2 = loopAudioRound2[beat * beatFrames + i]; e2 += s2*s2;
        }
        perBeatLoop1.push(e1);
        perBeatLoop2.push(e2);
      }

      return {
        perBeatNoLoop, perBeatLoop1, perBeatLoop2,
        noLoopEnergy: noLoopBeat4_5Energy,
        loopRound2Energy: loopRound2Beat0_1Energy,
        diffEnergy
      };
    });

    console.log(JSON.stringify(result, null, 2)); 
    expect(result.diffEnergy).toBeLessThan(0.001);
  });
});