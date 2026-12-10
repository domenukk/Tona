import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver_stub.dart';
import 'package:tona/src/core/models/studio_models.dart';

File _resolveRepoFile(String relativePath) {
  final direct = File(relativePath);
  if (direct.existsSync()) return direct;
  final inSub = File('tona/$relativePath');
  if (inSub.existsSync()) return inSub;
  final parent = File('../$relativePath');
  if (parent.existsSync()) return parent;
  throw StateError('Could not find file at $relativePath');
}

class _RecordingWorkletDriver extends WebAudioDriver {
  bool playing = false;
  double currentBpm = 128.0;
  double? seekedBeat;
  double? cutoff;
  double? resonance;
  double? volumeDb;
  String? lastScheduleJson;
  final List<String> loadedScripts = <String>[];
  final List<String> notesPlayed = <String>[];
  final List<String> waveformsPlayed = <String>[];
  final List<String> drumsPlayed = <String>[];

  @override
  bool get usesLookaheadScheduler => true;

  @override
  void init() {}

  @override
  void setLoop(double startBeat, double lengthBeats) {}

  @override
  void loadScript(String source) {
    loadedScripts.add(source);
  }

  @override
  void playSynthNote(
    String noteName, {
    double durationSec = 0.35,
    String waveform = 'sawtooth',
    double velocity = 0.85,
  }) {
    notesPlayed.add(noteName);
    waveformsPlayed.add(waveform);
  }

  @override
  void playDrum(String drumType, {double velocity = 0.85}) {
    drumsPlayed.add(drumType);
  }

  @override
  void playSampleSlice(
    String sampleName, {
    required int sliceIndex,
    int sliceCount = 16,
    double startRatio = 0.0,
    double endRatio = 1.0,
    double durationSec = 0.25,
    double pitchSemitones = 0.0,
    double cutoffHz = 6500.0,
    double resonanceQ = 1.5,
    double velocity = 0.90,
    int repeatCount = 1,
    bool isReversed = false,
    String filterType = 'lowpass',
  }) {}

  @override
  void syncSchedule(String scheduleJson) {
    lastScheduleJson = scheduleJson;
  }

  @override
  void setPlaying(bool playing, double bpm) {
    this.playing = playing;
    currentBpm = bpm;
  }

  @override
  void seekToBeat(double beat) {
    seekedBeat = beat;
  }

  @override
  double? getAudioClockBeat() => null;

  @override
  void setBpm(double bpm) {
    currentBpm = bpm;
  }

  @override
  void setFilterCutoff(double hz) {
    cutoff = hz;
  }

  @override
  void setResonance(double q) {
    resonance = q;
  }

  @override
  void setMasterVolumeDb(double db) {
    volumeDb = db;
  }

  @override
  void setSynthParams({
    required double attackMs,
    required double decayMs,
    required double sustain,
    required double releaseMs,
    required double drive,
    required double reverbMix,
  }) {}

  @override
  void setPunchInFx(
    String fxName, {
    required bool active,
    double intensity = 0.75,
  }) {}

  @override
  List<double> getSamplePeaks(String sampleName) => const <double>[];

  @override
  void pickAndUploadAudioFile(
    void Function(String fileName, double durationSec, List<double> peaks)
    onLoaded,
  ) {}
}

TonaDocumentLens _createSampleLens({
  String melodicInstrumentId = 'acid_303',
  String drumInstrumentId = 'snare_909',
}) {
  return TonaDocumentLens.fromJson(<String, dynamic>{
    'bpm': 130.0,
    'root': 'C3',
    'scale': 'minor',
    'in_code_values': <dynamic>[
      <String, dynamic>{
        'owner_id': 'master',
        'param_name': 'cutoff',
        'kind': 'numeric_frequency',
        'source_line': 1,
        'source_col_start': 1,
        'source_col_end': 8,
        'numeric_value': 2400.0,
        'unit': 'hz',
        'tag_value': '',
      },
      <String, dynamic>{
        'owner_id': 'master',
        'param_name': 'resonance',
        'kind': 'numeric_scalar',
        'source_line': 2,
        'source_col_start': 1,
        'source_col_end': 5,
        'numeric_value': 0.45,
        'unit': '',
        'tag_value': '',
      },
    ],
    'melodic_sequences': <dynamic>[
      <String, dynamic>{
        'instrument_id': melodicInstrumentId,
        'section_name': 'intro',
        'sequence_index': 0,
        'step_duration_beats': 0.25,
        'steps': <dynamic>[
          <String, dynamic>{
            'step_index': 0,
            'is_rest': false,
            'is_tie': false,
            'duration_steps': 1,
            'velocity': 0.9,
            'pitches': <dynamic>[
              <String, dynamic>{
                'note_name': 'C4',
                'midi': 60,
                'pitch_class': 'C',
                'octave': 4,
              },
            ],
          },
        ],
      },
    ],
    'drum_patterns': <dynamic>[
      <String, dynamic>{
        'instrument_id': drumInstrumentId,
        'section_name': 'intro',
        'pattern_index': 0,
        'steps': <dynamic>[
          <String, dynamic>{
            'step_index': 0,
            'state': 'accent',
            'velocity': 0.95,
            'subdivision': 1,
          },
          <String, dynamic>{
            'step_index': 1,
            'state': 'off',
            'velocity': 0.0,
            'subdivision': 1,
          },
        ],
      },
    ],
    'sections': <dynamic>[
      <String, dynamic>{
        'name': 'intro',
        'start_beat': 0.0,
        'duration_beats': 16.0,
      },
    ],
  });
}

void main() {
  group('M1.2 AudioWorklet Sole Web Audio Path & Zero JS Synth Tests', () {
    test(
      'Gate R (a): web/tonband.js has zero createOscillator calls, fetches WASM, implements peak/upload helpers, and is strictly < 1199 lines',
      () {
        final file = _resolveRepoFile('web/tonband.js');
        final content = file.readAsStringSync();
        final lines = file.readAsLinesSync();

        expect(
          lines.length,
          lessThan(1199),
          reason: 'web/tonband.js must stay strictly under 1199 lines',
        );

        expect(
          content.contains('createOscillator'),
          isFalse,
          reason:
              'Legacy JS oscillator synthesis must be completely removed from tonband.js',
        );

        expect(
          content.contains('tonband_wasm_bg.wasm'),
          isTrue,
          reason:
              'Must fetch compiled tonband_wasm_bg.wasm binary for AudioWorklet',
        );

        expect(
          content.contains("type: 'init_wasm'") ||
              content.contains('type: "init_wasm"'),
          isTrue,
          reason:
              'Must transfer wasmBytes to AudioWorklet via init_wasm message',
        );

        expect(
          content.contains('computePeaksCsv') &&
              content.contains('decodeAudioData'),
          isTrue,
          reason:
              'getSamplePeaksCsv and pickAndUploadAudioFile must decode real audio buffers and compute peaks',
        );
      },
    );

    test(
      'Gate R (b): tona_rust_worklet.js instantiates WASM, drives currentSchedule in process(), and handles all bridge messages',
      () {
        final file = _resolveRepoFile('web/tona_rust_worklet.js');
        final content = file.readAsStringSync();

        expect(
          content.contains("'tona-rust-audio-worklet-processor'"),
          isTrue,
          reason:
              'Must register tona-rust-audio-worklet-processor with AudioWorkletGlobalScope',
        );

        expect(
          content.contains('WebAssembly.instantiate'),
          isTrue,
          reason:
              'Must instantiate wasmBytes via WebAssembly.instantiate on init_wasm',
        );

        expect(
          content.contains('_advanceScheduleForBlock'),
          isTrue,
          reason:
              'Must drive note/drum/sampler triggers from currentSchedule during process()',
        );

        for (final msgType in <String>[
          "'init_wasm'",
          "'load_script'",
          "'set_schedule'",
          "'set_playing'",
          "'transport'",
          "'seek_to_beat_warm'",
          "'set_node_parameter'",
          "'set_param'",
          "'trigger_punch_in_fx'",
          "'set_bpm'",
          "'set_loop'",
          "'play_note'",
          "'play_drum'",
          "'play_sample_slice'",
          "'set_synth_params'",
          "'load_sample_pcm'",
        ]) {
          expect(
            content.contains(msgType),
            isTrue,
            reason: 'tona_rust_worklet.js must handle message type $msgType',
          );
        }

        expect(
          content.contains('render_planar_block'),
          isTrue,
          reason:
              'Must render float32 stereo blocks via wasmRuntime.render_planar_block',
        );

        expect(
          content.contains('new Proxy'),
          isFalse,
          reason:
              'tona_rust_worklet.js must use real wasm-bindgen glue without Proxy import mocks',
        );

        expect(
          content.toLowerCase().contains('0x9e3779b9'),
          isFalse,
          reason:
              'tona_rust_worklet.js must not seed crypto.getRandomValues with a hardcoded constant',
        );

        expect(
          content.contains('Math.random()') && content.contains('Date.now()'),
          isTrue,
          reason:
              'tona_rust_worklet.js crypto.getRandomValues fallback must draw dynamic entropy from Math.random() and Date.now()',
        );

        expect(
          content.contains('escape(') || content.contains('unescape('),
          isFalse,
          reason:
              'tona_rust_worklet.js TextDecoder/TextEncoder must use direct UTF-8 byte decoding/encoding without deprecated escape/unescape',
        );

        expect(
          content.contains('Array.from(audioBuf.getChannelData'),
          isFalse,
          reason:
              'pickAudioFile must transfer Float32Array directly instead of boxing samples with Array.from',
        );

        final workerFile = _resolveRepoFile('web/tona_studio_worker.js');
        final workerContent = workerFile.readAsStringSync();
        expect(
          workerContent.contains('new Proxy'),
          isFalse,
          reason:
              'tona_studio_worker.js must use real wasm-bindgen glue without Proxy import mocks',
        );
        expect(
          workerContent.contains('pkg/tona_studio_wasm.js'),
          isTrue,
          reason:
              'tona_studio_worker.js must load wasm-bindgen generated pkg/tona_studio_wasm.js',
        );
      },
    );

    test(
      'Gate R (b2): wasm-bindgen generated pkg/tonband_wasm.js and pkg/tona_studio_wasm.js instantiate WASM and render real audio/state',
      () {
        final audioJs = _resolveRepoFile('web/pkg/tonband_wasm.js');
        final audioWasm = _resolveRepoFile('web/pkg/tonband_wasm_bg.wasm');
        final studioJs = _resolveRepoFile('web/pkg/tona_studio_wasm.js');
        final studioWasm = _resolveRepoFile('web/pkg/tona_studio_wasm_bg.wasm');

        final script = '''
const fs = require('fs');
const vm = require('vm');
vm.runInThisContext(fs.readFileSync(${jsonEncode(audioJs.absolute.path)}, 'utf8'));
vm.runInThisContext(fs.readFileSync(${jsonEncode(studioJs.absolute.path)}, 'utf8'));
const audioBytes = fs.readFileSync(${jsonEncode(audioWasm.absolute.path)});
const studioBytes = fs.readFileSync(${jsonEncode(studioWasm.absolute.path)});
(async () => {
  await tonband_wasm_bindgen({ module_or_path: audioBytes });
  const rt = new tonband_wasm_bindgen.WasmAudioRuntime(48000);
  const summaryJson = rt.load_script('bpm = 128\\nkick = Drum(#kick)\\nkick [x _ x _]\\n');
  rt.set_playing(true);
  const left = new Float32Array(128);
  const right = new Float32Array(128);
  let maxPeak = 0;
  for (let i = 0; i < 40; i++) {
    rt.render_planar_block(left, right);
    for (let s = 0; s < 128; s++) {
      maxPeak = Math.max(maxPeak, Math.abs(left[s]), Math.abs(right[s]));
    }
  }
  await wasm_bindgen({ module_or_path: studioBytes });
  wasm_bindgen.tona_studio_wasm_init();
  const stateJson = wasm_bindgen.tona_studio_wasm_get_state_json();
  console.log(JSON.stringify({
    summary: JSON.parse(summaryJson),
    maxPeak,
    hasStudioBpm: stateJson.includes('"bpm"')
  }));
})();
''';
        final res = Process.runSync('node', <String>['-e', script]);
        expect(
          res.exitCode,
          equals(0),
          reason: 'wasm-bindgen execution failed: ${res.stderr}',
        );
        final parsed =
            jsonDecode((res.stdout as String).trim()) as Map<String, dynamic>;
        expect((parsed['summary'] as Map<String, dynamic>)['ok'], isTrue);
        expect((parsed['maxPeak'] as num).toDouble(), greaterThan(0.1));
        expect(parsed['hasStudioBpm'], isTrue);
      },
    );

    test(
      'Gate R (c): WebAudioDriverWeb communicates with TonbandBridge without fallback JS oscillators',
      () {
        final webFile = _resolveRepoFile(
          'lib/src/core/bridge/web_audio/web_audio_driver_web.dart',
        );
        final content = webFile.readAsStringSync();

        expect(
          content.contains('createOscillator'),
          isFalse,
          reason: 'WebAudioDriverWeb must not call createOscillator',
        );

        expect(
          content.contains('usesLookaheadScheduler => true'),
          isTrue,
          reason:
              'WebAudioDriverWeb uses lookahead/worklet scheduler so JS timer step sequencer is bypassed',
        );

        expect(
          content.contains('_bridge?.loadScript'),
          isTrue,
          reason: 'loadScript must communicate with TonbandBridge',
        );

        const stub = WebAudioDriverStub();
        expect(stub.usesLookaheadScheduler, isFalse);
        expect(stub.getAudioClockBeat(), isNull);
      },
    );

    test(
      'Gate R (d): Production syncLensParameters and TonaStudioControllerRuntimeSync call WebAudioDriver.loadScript and syncSchedule',
      () {
        final sequencer = WebAudioStepSequencer();
        final driver = _RecordingWorkletDriver();
        final lens = _createSampleLens();

        sequencer.syncLensParameters(
          lens,
          driver,
          activeSection: 'intro',
          sourceCode:
              'bpm: 130\nsynth acid_303: PolySynth { waveform: #square }\nacid_303 > master\n',
        );

        expect(
          driver.loadedScripts,
          hasLength(1),
          reason:
              'syncLensParameters must forward active Tona source to driver.loadScript',
        );
        expect(driver.loadedScripts.single, contains('acid_303'));

        expect(
          driver.lastScheduleJson,
          isNotNull,
          reason:
              'Step sequencer must dispatch compiled JSON schedule to driver',
        );

        final decoded =
            jsonDecode(driver.lastScheduleJson!) as Map<String, dynamic>;
        expect(decoded['bpm'], 130.0);
        expect(decoded['drums'], isNotEmpty);
        expect(decoded['synths'], isNotEmpty);

        // Also test TonaStudioController.syncLiveAudioEngine & applyRuntimeState
        final controllerDriver = _RecordingWorkletDriver();
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: controllerDriver,
          initialScript:
              'bpm: 136\nsynth bass_reese: PolySynth { waveform: #saw }\nbass_reese > master\n',
        );
        addTearDown(controller.dispose);

        controller.syncLiveAudioEngine();
        expect(
          controllerDriver.loadedScripts,
          isNotEmpty,
          reason:
              'TonaStudioControllerRuntimeSync.syncLiveAudioEngine must call webAudio.loadScript',
        );
        expect(controllerDriver.loadedScripts.last, contains('bass_reese'));

        controller.applyRuntimeState(
          source:
              'bpm: 140\nsynth pad_warm: PolySynth { waveform: #sine }\npad_warm > master\n',
          playing: true,
          bpmOverride: 140.0,
        );
        expect(controllerDriver.loadedScripts.last, contains('pad_warm'));
        expect(controllerDriver.playing, isTrue);
        expect(controllerDriver.currentBpm, 140.0);
      },
    );

    test(
      'Gate R (e): Dynamic track resolution has zero hardcoded lead/kick fallbacks',
      () {
        final driverFile = _resolveRepoFile(
          'lib/src/core/bridge/web_audio/web_audio_driver.dart',
        );
        final driverSource = driverFile.readAsStringSync();
        expect(
          driverSource.contains(": 'lead'"),
          isFalse,
          reason:
              'web_audio_driver.dart must not contain hardcoded lead track fallback',
        );
        expect(
          driverSource.contains(": 'kick'"),
          isFalse,
          reason:
              'web_audio_driver.dart must not contain hardcoded kick track fallback',
        );

        final sequencer = WebAudioStepSequencer();
        final driver = _RecordingWorkletDriver();

        // 1. Empty lens with zero tracks/sequences/patterns must NOT fabricate 'lead' or 'kick'
        const emptyLens = TonaDocumentLens.empty;
        expect(sequencer.resolveMelodicTrackId(emptyLens, 0), isNull);
        expect(sequencer.resolveDrumTrackId(emptyLens, 0), isNull);

        sequencer.auditionSequenceNotes(
          emptyLens,
          driver,
          seqIndex: 0,
          noteNames: const <String>['C4'],
          velocity: 0.85,
        );
        sequencer.auditionDrumStep(
          emptyLens,
          driver,
          patternIndex: 0,
          state: DrumStepState.accent,
          velocity: 0.95,
        );
        expect(
          driver.notesPlayed,
          isEmpty,
          reason:
              'auditionSequenceNotes must return early when no melodic tracks exist',
        );
        expect(
          driver.drumsPlayed,
          isEmpty,
          reason:
              'auditionDrumStep must return early when no drum tracks exist',
        );

        // 2. Non-empty lens resolves actual instrument IDs ('acid_303', 'snare_909')
        final activeLens = _createSampleLens(
          melodicInstrumentId: 'acid_303',
          drumInstrumentId: 'snare_909',
        );
        expect(sequencer.resolveMelodicTrackId(activeLens, 99), 'acid_303');
        expect(sequencer.resolveDrumTrackId(activeLens, 99), 'snare_909');

        sequencer.auditionSequenceNotes(
          activeLens,
          driver,
          seqIndex: 99,
          noteNames: const <String>['F3'],
          velocity: 0.9,
        );
        sequencer.auditionDrumStep(
          activeLens,
          driver,
          patternIndex: 99,
          state: DrumStepState.hit,
          velocity: 0.8,
        );
        expect(driver.notesPlayed, <String>['F3']);
        expect(driver.waveformsPlayed, <String>['square']);
        expect(driver.drumsPlayed, <String>['snare']);
      },
    );

    test(
      'Gate R (f): All web/*.js files are compiled from TypeScript (src/worker/*.ts) and web/index.html has zero inline JS blocks',
      () {
        final webDir = Directory(
          _resolveRepoFile('web/index.html').parent.path,
        );
        final jsFiles =
            webDir
                .listSync()
                .whereType<File>()
                .where((f) => f.path.endsWith('.js'))
                .map((f) => f.uri.pathSegments.last)
                .toSet();
        expect(
          jsFiles,
          equals(<String>{
            'tonband.js',
            'tona_rust_worklet.js',
            'tona_studio_worker.js',
            'sw.js',
            'telemetry_decoder.js',
            'live_session_bridge.js',
            'vocal_models.js',
            'wasm_plugin_host.js',
            'web_video_muxer.js',
          }),
          reason:
              'Only TypeScript-compiled worker/worklet/bridge/sw scripts may exist in web/ root (no duplicate wasm-bindgen wrappers)',
        );
        for (final jsName in jsFiles) {
          final tsName = '${jsName.substring(0, jsName.length - 3)}.ts';
          final tsFile = _resolveRepoFile('../src/worker/$tsName');
          expect(
            tsFile.existsSync(),
            isTrue,
            reason:
                'Every web/$jsName must have an authoritative TypeScript source at src/worker/$tsName',
          );
        }

        final pkgDir = Directory('${webDir.path}/pkg');
        final pkgJsFiles =
            pkgDir
                .listSync()
                .whereType<File>()
                .where((f) => f.path.endsWith('.js'))
                .map((f) => f.uri.pathSegments.last)
                .toSet();
        expect(
          pkgJsFiles,
          equals(<String>{'tonband_wasm.js', 'tona_studio_wasm.js'}),
          reason:
              'web/pkg/ must contain exactly tonband_wasm.js and tona_studio_wasm.js',
        );
        for (final jsName in pkgJsFiles) {
          final jsContent = File('${pkgDir.path}/$jsName').readAsStringSync();
          expect(
            jsContent.contains('@generated file from wasm-bindgen') ||
                jsContent.contains('wasm_bindgen'),
            isTrue,
            reason:
                'web/pkg/$jsName must be genuine compiler-generated wasm-bindgen output',
          );
          final wasmName = '${jsName.substring(0, jsName.length - 3)}_bg.wasm';
          expect(
            File('${pkgDir.path}/$wasmName').existsSync(),
            isTrue,
            reason: 'web/pkg/$wasmName must exist alongside $jsName',
          );
        }
        expect(
          File('${webDir.path}/tona_studio_wasm.wasm').existsSync(),
          isFalse,
          reason:
              'No duplicate root web/tona_studio_wasm.wasm binary should exist; web/pkg/tona_studio_wasm_bg.wasm is canonical',
        );

        final indexHtml = _resolveRepoFile('web/index.html').readAsStringSync();
        expect(
          indexHtml.contains('<script>'),
          isFalse,
          reason: 'web/index.html must not contain inline <script> JS blocks',
        );
      },
    );
  });
}
