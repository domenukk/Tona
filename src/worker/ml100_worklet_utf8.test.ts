import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { describe, expect, it } from 'vitest';

interface WorkletTextEncoder {
  encode(input?: string): Uint8Array;
  encodeInto(source: string, destination: Uint8Array): { read: number; written: number };
}

interface WorkletTextDecoder {
  decode(input?: ArrayBufferView | ArrayBuffer): string;
}

interface IsolatedWorkletUtf8Scope {
  readonly TextEncoder: new () => WorkletTextEncoder;
  readonly TextDecoder: new () => WorkletTextDecoder;
}

function loadWorkletPolyfillsInIsolatedRealm(): IsolatedWorkletUtf8Scope {
  const workletJsPath = path.resolve(process.cwd(), 'tona', 'web', 'tona_rust_worklet.js');
  const scriptSource = fs.readFileSync(workletJsPath, 'utf8');
  const sandbox: Record<string, unknown> = {
    Math,
    Date,
    ArrayBuffer,
    Uint8Array,
    Int32Array,
    Float32Array,
    DataView,
    Atomics,
    String,
    Number,
    Boolean,
    Map,
    Set,
    Error,
    TypeError,
    RangeError,
  };
  sandbox.globalThis = sandbox;
  vm.runInNewContext(scriptSource, sandbox, { filename: 'tona_rust_worklet.js' });
  const encCtor = sandbox.TextEncoder as (new () => WorkletTextEncoder) | undefined;
  const decCtor = sandbox.TextDecoder as (new () => WorkletTextDecoder) | undefined;
  if (typeof encCtor !== 'function' || typeof decCtor !== 'function') {
    throw new Error('tona_rust_worklet.js did not install TextEncoder/TextDecoder polyfills');
  }
  return { TextEncoder: encCtor, TextDecoder: decCtor };
}

describe('ML.100c AudioWorklet RFC 3629 UTF-8 TextEncoder/TextDecoder polyfills', () => {
  it('never truncates multi-byte codepoints or splits surrogate pairs in encodeInto across every capacity', () => {
    const { TextEncoder: PolyEnc, TextDecoder: PolyDec } = loadWorkletPolyfillsInIsolatedRealm();
    const polyEnc = new PolyEnc();
    const polyDec = new PolyDec();
    const nativeEnc = new TextEncoder();
    const nativeDec = new TextDecoder();

    const corpus = 'Aé€🎹🎧 Eisbär — 120bpm → #transparent';
    const fullExpected = nativeEnc.encode(corpus);
    expect(Array.from(polyEnc.encode(corpus))).toEqual(Array.from(fullExpected));
    expect(polyDec.decode(fullExpected)).toBe(corpus);

    for (let cap = 0; cap <= fullExpected.length + 4; cap += 1) {
      const polyDest = new Uint8Array(cap).fill(0xaa);
      const nativeDest = new Uint8Array(cap).fill(0xaa);
      const polyRes = polyEnc.encodeInto(corpus, polyDest);
      const nativeRes = nativeEnc.encodeInto(corpus, nativeDest);

      expect(polyRes).toEqual(nativeRes);
      expect(Array.from(polyDest)).toEqual(Array.from(nativeDest));
      const writtenSlice = polyDest.subarray(0, polyRes.written);
      expect(nativeDec.decode(writtenSlice)).toBe(corpus.slice(0, polyRes.read));
      expect(polyDec.decode(writtenSlice)).toBe(corpus.slice(0, polyRes.read));
    }
  });

  it('replaces lone surrogates and ill-formed/overlong/truncated UTF-8 sequences per WHATWG/RFC 3629', () => {
    const { TextEncoder: PolyEnc, TextDecoder: PolyDec } = loadWorkletPolyfillsInIsolatedRealm();
    const polyEnc = new PolyEnc();
    const polyDec = new PolyDec();
    const nativeEnc = new TextEncoder();
    const nativeDec = new TextDecoder();

    const loneSurrogates = ['a\ud83cb', '\ud83c', '\udfb9x', '\udfb9\ud83c'];
    for (const sample of loneSurrogates) {
      expect(Array.from(polyEnc.encode(sample))).toEqual(Array.from(nativeEnc.encode(sample)));
      const dest = new Uint8Array(4);
      expect(polyEnc.encodeInto(sample, dest)).toEqual(nativeEnc.encodeInto(sample, dest));
    }

    const malformedVectors: readonly Uint8Array[] = [
      new Uint8Array([0xc0, 0xaf]), // overlong '/'
      new Uint8Array([0xe0, 0x80, 0xaf]), // overlong 3-byte
      new Uint8Array([0xed, 0xa0, 0x80]), // CESU-8 lead surrogate U+D800
      new Uint8Array([0xed, 0xbf, 0xbf]), // CESU-8 trail surrogate U+DFFF
      new Uint8Array([0xf0, 0x82, 0x82, 0xac]), // overlong 4-byte
      new Uint8Array([0xf4, 0x90, 0x80, 0x80]), // > U+10FFFF
      new Uint8Array([0xe2, 0x82, 0x41]), // truncated 3-byte followed by 'A'
      new Uint8Array([0xf0, 0x9f, 0x8e, 0x42]), // truncated 4-byte followed by 'B'
      new Uint8Array([0xc3]), // trailing 2-byte starter at EOF
      new Uint8Array([0x80, 0xbf, 0xff]), // stray continuations & 0xFF
    ];
    for (const vec of malformedVectors) {
      expect(polyDec.decode(vec)).toBe(nativeDec.decode(vec));
    }

    // Sub-slice ArrayBufferView offset/length fidelity.
    const backing = new Uint8Array([0xff, 0xf0, 0x9f, 0x8e, 0xb9, 0xff]);
    const view = new DataView(backing.buffer, 1, 4);
    expect(polyDec.decode(view)).toBe('🎹');
  });
});
