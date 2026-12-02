/**
 * Deterministic binary WAV, SMF MIDI, AudioWorklet WASM DSP plugin, ZIP, and Ableton `.als`
 * helpers shared by `e2e/m40_workflows_and_seams_e2e.spec.ts`.
 */

export function buildStereoPcm16WavBytes(
  sr: number,
  frames: number,
  freqL: number,
  freqR: number,
): Uint8Array {
  const dataBytes = frames * 4;
  const buf = new ArrayBuffer(44 + dataBytes);
  const v = new DataView(buf);
  const tag = (off: number, s: string): void => {
    for (let i = 0; i < 4; i += 1) v.setUint8(off + i, s.charCodeAt(i));
  };
  tag(0, 'RIFF');
  v.setUint32(4, 36 + dataBytes, true);
  tag(8, 'WAVE');
  tag(12, 'fmt ');
  v.setUint32(16, 16, true);
  v.setUint16(20, 1, true);
  v.setUint16(22, 2, true);
  v.setUint32(24, sr, true);
  v.setUint32(28, sr * 4, true);
  v.setUint16(32, 4, true);
  v.setUint16(34, 16, true);
  tag(36, 'data');
  v.setUint32(40, dataBytes, true);
  for (let i = 0; i < frames; i += 1) {
    v.setInt16(44 + i * 4, Math.round(Math.sin((2 * Math.PI * freqL * i) / sr) * 0.5 * 32767), true);
    v.setInt16(46 + i * 4, Math.round(Math.sin((2 * Math.PI * freqR * i) / sr) * 0.45 * 32767), true);
  }
  return new Uint8Array(buf);
}

export function buildMinimalSmfMidiBytes(): Uint8Array {
  const ev = [
    0x00, 0x90, 0x3c, 0x64, 0x78, 0x80, 0x3c, 0x00, 0x00, 0x90, 0x40, 0x60, 0x78, 0x80, 0x40, 0x00,
    0x00, 0x90, 0x43, 0x68, 0x78, 0x80, 0x43, 0x00, 0x00, 0x90, 0x47, 0x62, 0x78, 0x80, 0x47, 0x00,
    0x00, 0xff, 0x2f, 0x00,
  ];
  return new Uint8Array([
    0x4d, 0x54, 0x68, 0x64, 0, 0, 0, 6, 0, 0, 0, 1, 1, 0xe0, 0x4d, 0x54, 0x72, 0x6b, 0, 0, 0,
    ev.length, ...ev,
  ]);
}

export function buildStereoGainWasmPluginBytes(): Uint8Array {
  const uleb = (n: number): number[] => {
    const out: number[] = [];
    let v = n >>> 0;
    do {
      let b = v & 0x7f;
      v >>>= 7;
      if (v !== 0) b |= 0x80;
      out.push(b);
    } while (v !== 0);
    return out;
  };
  const f32 = (val: number): number[] => {
    const b = new ArrayBuffer(4);
    new DataView(b).setFloat32(0, val, true);
    return Array.from(new Uint8Array(b));
  };
  const sec = (id: number, p: readonly number[]): number[] => [id, ...uleb(p.length), ...p];
  const str = (s: string): number[] => {
    const u = Array.from(Buffer.from(s, 'utf8'));
    return [...uleb(u.length), ...u];
  };
  const fnInit = [0x00, 0x41, 0x00, 0x43, ...f32(0.5), 0x38, 0x02, 0x00, 0x0b];
  const fnSetParam = [0x00, 0x20, 0x00, 0x45, 0x04, 0x40, 0x41, 0x00, 0x20, 0x01, 0x38, 0x02, 0x00, 0x0b, 0x0b];
  const fnParamCount = [0x00, 0x41, 0x01, 0x0b];
  const fnProcess = [
    0x02, 0x02, 0x7f, 0x01, 0x7d, 0x41, 0x00, 0x2a, 0x02, 0x00, 0x21, 0x07, 0x41, 0x00, 0x21, 0x05,
    0x02, 0x40, 0x03, 0x40, 0x20, 0x05, 0x20, 0x04, 0x4f, 0x0d, 0x01, 0x20, 0x05, 0x41, 0x02, 0x74,
    0x21, 0x06, 0x20, 0x02, 0x20, 0x06, 0x6a, 0x20, 0x00, 0x20, 0x06, 0x6a, 0x2a, 0x02, 0x00, 0x20,
    0x07, 0x94, 0x38, 0x02, 0x00, 0x20, 0x03, 0x20, 0x06, 0x6a, 0x20, 0x01, 0x20, 0x06, 0x6a, 0x2a,
    0x02, 0x00, 0x20, 0x07, 0x94, 0x43, ...f32(0.5), 0x94, 0x38, 0x02, 0x00, 0x20, 0x05, 0x41, 0x01,
    0x6a, 0x21, 0x05, 0x0c, 0x00, 0x0b, 0x0b, 0x0b,
  ];
  const typeSec = sec(1, [
    4, 0x60, 1, 0x7d, 0, 0x60, 2, 0x7f, 0x7d, 0, 0x60, 0, 1, 0x7f, 0x60, 5, 0x7f, 0x7f, 0x7f, 0x7f,
    0x7f, 0,
  ]);
  const exportSec = sec(7, [
    5, ...str('memory'), 2, 0, ...str('init'), 0, 0, ...str('set_param'), 0, 1,
    ...str('get_param_count'), 0, 2, ...str('process'), 0, 3,
  ]);
  const bodies = [fnInit, fnSetParam, fnParamCount, fnProcess].flatMap((b) => [...uleb(b.length), ...b]);
  return new Uint8Array([
    0, 0x61, 0x73, 0x6d, 1, 0, 0, 0, ...typeSec, ...sec(3, [4, 0, 1, 2, 3]), ...sec(5, [1, 0, 1]),
    ...exportSec, ...sec(10, [4, ...bodies]),
  ]);
}

export function parseZipLocalEntryNames(zipBytes: Buffer): string[] {
  const names: string[] = [];
  let off = 0;
  while (off + 30 <= zipBytes.length && zipBytes.readUInt32LE(off) === 0x04034b50) {
    const compSize = zipBytes.readUInt32LE(off + 18);
    const nameLen = zipBytes.readUInt16LE(off + 26);
    const extraLen = zipBytes.readUInt16LE(off + 28);
    if (off + 30 + nameLen > zipBytes.length) break;
    names.push(zipBytes.subarray(off + 30, off + 30 + nameLen).toString('utf8'));
    off += 30 + nameLen + extraLen + compSize;
  }
  return names;
}

export function parseAlsWarpMarkers(
  xml: string,
): Array<{ id: number; secTime: number; beatTime: number }> {
  const out: Array<{ id: number; secTime: number; beatTime: number }> = [];
  const re = /<WarpMarker\s+Id="(\d+)"\s+SecTime="([0-9.+-eE]+)"\s+BeatTime="([0-9.+-eE]+)"\s*\/>/g;
  for (let m = re.exec(xml); m !== null; m = re.exec(xml)) {
    out.push({ id: Number(m[1]), secTime: Number(m[2]), beatTime: Number(m[3]) });
  }
  return out;
}
