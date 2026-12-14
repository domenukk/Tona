import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/store/studio_preferences_store.dart';
import 'package:tona/src/features/midi/midi.dart';

import 'test_font_loader.dart';

const String _kSixTrackScript = '''
bpm: 128
meter: 4/4
scale: #minor

sub = Sub(cutoff: 140hz, res: 0.15)
lead = Saw(cutoff: 2400hz, res: 0.35, drive: 0.25)
kick = Drum(kit: #808)
snare = Drum(kit: #808)
hat = Drum(kit: #808)
clap = Drum(kit: #808)

#intro 4bars {
    sub [C2 _ C2 _ G1 _ A1 _]
    lead [C4 E4 G4 B4 C5 B4 G4 E4]
    kick [x _ _ _ x _ _ _ x _ _ _ x _ _ _]
    snare [_ _ _ _ x _ _ _ _ _ _ _ x _ _ _]
    hat [x x x x x x x x x x x x x x x x]
    clap [_ _ _ _ _ _ _ _ _ _ _ _ x _ _ _]
}
''';

class _SilentWebAudioDriver extends WebAudioDriver {
  @override
  void init() {}
  @override
  void playSynthNote(
    String noteName, {
    double durationSec = 0.35,
    String waveform = 'sawtooth',
    double velocity = 0.85,
  }) {}
  @override
  void playDrum(String drumType, {double velocity = 0.85}) {}
  @override
  void setPlaying(bool playing, double bpm) {}
  @override
  void setBpm(double bpm) {}
  @override
  void setFilterCutoff(double hz) {}
  @override
  void setResonance(double q) {}
  @override
  void setMasterVolumeDb(double db) {}
  @override
  void setNodeParameter(String nodeName, String paramName, double value) {}
}

class _StalledMidiBackend extends MidiBackend {
  int initializeCallCount = 0;
  final Completer<void> _neverCompletes = Completer<void>();
  final StreamController<MidiMessage> _msgCtrl =
      StreamController<MidiMessage>.broadcast();
  final StreamController<MidiMessage> _outCtrl =
      StreamController<MidiMessage>.broadcast();
  final StreamController<List<MidiDevice>> _devCtrl =
      StreamController<List<MidiDevice>>.broadcast();

  @override
  List<MidiDevice> get devices => const <MidiDevice>[];

  @override
  Stream<List<MidiDevice>> get devicesStream => _devCtrl.stream;

  @override
  Stream<MidiMessage> get messageStream => _msgCtrl.stream;

  @override
  Stream<MidiMessage> get outboundMessageStream => _outCtrl.stream;

  @override
  List<MidiMessage> get outboundMessages => const <MidiMessage>[];

  @override
  Future<void> initialize() {
    initializeCallCount += 1;
    return _neverCompletes.future;
  }

  @override
  void sendMessage(MidiMessage message) {}

  @override
  void sendRawBytes(List<int> bytes, {String? targetDeviceId}) {}

  @override
  void clearOutboundHistory() {}

  @override
  void dispose() {
    _msgCtrl.close();
    _outCtrl.close();
    _devCtrl.close();
  }
}

File _resolveRepoFile(String relativePath) {
  for (final String candidate in <String>[
    relativePath,
    '../$relativePath',
    'tona/$relativePath',
  ]) {
    final File f = File(candidate);
    if (f.existsSync()) return f;
  }
  throw StateError('Unable to locate repository file: $relativePath');
}

Semantics _ancestorSemanticsWithLabel(
  WidgetTester tester,
  Finder target,
  String expectedLabel,
) {
  final Iterable<Semantics> matches = tester
      .widgetList<Semantics>(
        find.ancestor(of: target, matching: find.byType(Semantics)),
      )
      .where((Semantics s) => s.properties.label == expectedLabel);
  expect(
    matches,
    isNotEmpty,
    reason: 'Expected ancestor Semantics(label: "$expectedLabel") for $target',
  );
  return matches.first;
}

Future<TonaStudioController> _createController(
  WidgetTester tester,
  String tag, {
  required Size surfaceSize,
  String script = _kSixTrackScript,
}) async {
  await loadRealTestFonts();
  await tester.binding.setSurfaceSize(surfaceSize);
  tester.view.physicalSize = surfaceSize;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() async {
    await tester.binding.setSurfaceSize(null);
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });

  final Directory dir = Directory(
    '${Directory.systemTemp.path}/tona_m19_13_$tag',
  )..createSync(recursive: true);
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });

  final StudioPreferencesStore prefsStore = StudioPreferencesStore(
    storage: DefaultPreferencesStorage(storageDir: '${dir.path}/prefs'),
  );
  await prefsStore.initialize();

  final TonaStudioController controller = TonaStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    webAudioDriver: _SilentWebAudioDriver(),
    initialIsPlaying: false,
    initialScript: script,
    preferencesStore: prefsStore,
  );
  addTearDown(controller.dispose);
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  controller.loadScript(script, quantized: false);
  return controller;
}

void main() {
  test(
    'M19.13 (1 & 2): TonaStudioController.initialize bounds stalled MIDI init with timeout, and mountFallbackNode lazily starts hardware-clock AudioBufferSourceNode pump with zero ScriptProcessorNode',
    () async {
      await loadRealTestFonts();
      final _StalledMidiBackend stalledBackend = _StalledMidiBackend();
      MidiHardwareService.resetInstance(
        MidiHardwareService(backend: stalledBackend),
      );
      addTearDown(MidiHardwareService.resetInstance);

      final Directory dir = Directory.systemTemp.createTempSync(
        'tona_m19_13_midi_timeout_',
      );
      addTearDown(() {
        if (dir.existsSync()) dir.deleteSync(recursive: true);
      });

      final TonaStudioController controller = TonaStudioController(
        bridge: TonaRustBridge.open(storageDirPath: dir.path),
        webAudioDriver: _SilentWebAudioDriver(),
        initialIsPlaying: false,
        initialScript: _kSixTrackScript,
      );
      addTearDown(controller.dispose);

      expect(
        TonaStudioController.midiHardwareInitTimeout,
        lessThanOrEqualTo(const Duration(milliseconds: 500)),
      );
      final Stopwatch sw = Stopwatch()..start();
      await controller
          .initialize(startTelemetryLoop: false, restoreFromDisk: false)
          .timeout(const Duration(seconds: 6));
      sw.stop();

      expect(stalledBackend.initializeCallCount, equals(1));
      expect(
        sw.elapsedMilliseconds,
        lessThan(4000),
        reason:
            'TonaStudioController.initialize must bound MidiHardwareService.initialize() with midiHardwareInitTimeout instead of hanging',
      );

      final String webMidiSrc =
          _resolveRepoFile(
            'lib/src/features/midi/midi_hardware_service_web.dart',
          ).readAsStringSync();
      expect(webMidiSrc, contains('kWebMidiInitTimeout'));
      expect(webMidiSrc, contains('timeout: kWebMidiInitTimeout'));
      expect(webMidiSrc, contains('promise.toDart.timeout(timeout)'));

      final String workletTs =
          _resolveRepoFile(
            'src/worker/tona_rust_worklet.ts',
          ).readAsStringSync();
      final String audioTs =
          _resolveRepoFile('src/worker/tonband.ts').readAsStringSync();
      expect(workletTs, contains('const ensureScheduledPump = (): boolean =>'));
      expect(workletTs, isNot(contains('createScriptProcessor')));
      expect(workletTs, contains("m.type === 'play_note'"));
      expect(workletTs, contains("m.type === 'start_take_recording'"));
      expect(workletTs, contains('if (isTrigger(msg)) ensureScheduledPump();'));
      expect(
        audioTs,
        contains(
          'if (state.isPlaying && !sentPlay && !(deferPlay && sync.active)) node.port.postMessage({ type: "set_playing", playing: true, bpm: state.currentBpm',
        ),
      );

      final Directory tsOutDir = Directory.systemTemp.createTempSync(
        'tona_m19_13_ts_eval_',
      );
      addTearDown(() {
        if (tsOutDir.existsSync()) tsOutDir.deleteSync(recursive: true);
      });
      // Run the TypeScript CLI script through `node` directly: the `node_modules/.bin/tsc` and
      // `npx` launchers are POSIX shell shims that Windows cannot spawn as executables.
      File? localTscCli;
      for (final String candidate in <String>[
        'node_modules/typescript/bin/tsc',
        '../node_modules/typescript/bin/tsc',
        '../../web/node_modules/typescript/bin/tsc',
      ]) {
        final File f = File(candidate);
        if (f.existsSync()) {
          localTscCli = f.absolute;
          break;
        }
      }
      final String tsconfigAbsPath =
          _resolveRepoFile('tsconfig.worker.json').absolute.path;
      final ProcessResult tscRes =
          localTscCli != null
              ? Process.runSync('node', <String>[
                localTscCli.path,
                '-p',
                tsconfigAbsPath,
                '--outDir',
                tsOutDir.path,
              ])
              : Process.runSync(
                Platform.isWindows ? 'tsc.cmd' : 'tsc',
                <String>['-p', tsconfigAbsPath, '--outDir', tsOutDir.path],
              );
      expect(
        tscRes.exitCode,
        equals(0),
        reason:
            'TypeScript compilation failed (run `npm ci` or ensure `tsc` is on PATH): ${tscRes.stdout}\n${tscRes.stderr}',
      );
      // Forward slashes keep the Windows temp path valid inside the JavaScript string literal.
      final String tsOutDirJsPath = tsOutDir.path.replaceAll(r'\', '/');
      final String nodeEval = '''
require('$tsOutDirJsPath/tona_rust_worklet.js');
const TonaRustAudioWorkletProcessor = globalThis.TonaRustAudioWorkletProcessor;
let scriptProcessorCreatedCount = 0;
let bufferSourceCreatedCount = 0;
const fakeCtx = {
  state: 'running',
  currentTime: 0.0,
  sampleRate: 48000,
  destination: {},
  createGain: () => ({ gain: { value: 0 }, connect: () => {} }),
  createBuffer: (channels, length, sampleRate) => {
    const channelArrays = Array.from({ length: channels }, () => new Float32Array(length));
    return {
      numberOfChannels: channels,
      length,
      sampleRate,
      getChannelData: (idx) => channelArrays[idx],
    };
  },
  createBufferSource: () => {
    bufferSourceCreatedCount += 1;
    return {
      buffer: null,
      onended: null,
      connect: () => {},
      disconnect: () => {},
      start: () => {},
      stop: () => {},
    };
  },
  createScriptProcessor: () => {
    scriptProcessorCreatedCount += 1;
    return { onaudioprocess: null, connect: () => {}, disconnect: () => {} };
  },
};
const node = TonaRustAudioWorkletProcessor.mountFallbackNode(fakeCtx, null, null);
node.port.postMessage({ type: 'init_wasm', sampleRate: 48000 });
node.port.postMessage({ type: 'load_script', source: 'bpm: 128' });
node.port.postMessage({ type: 'set_playing', playing: false, bpm: 128 });
const scriptBefore = scriptProcessorCreatedCount;
const sourcesBefore = bufferSourceCreatedCount;
node.port.postMessage({ type: 'set_playing', playing: true, bpm: 128 });
const scriptAfter = scriptProcessorCreatedCount;
const sourcesAfter = bufferSourceCreatedCount;
node.disconnect();
console.log(JSON.stringify({ scriptBefore, scriptAfter, sourcesBefore, sourcesAfter }));
''';
      final ProcessResult nodeRes = Process.runSync('node', <String>[
        '-e',
        nodeEval,
      ]);
      expect(nodeRes.exitCode, equals(0), reason: '${nodeRes.stderr}');
      final Map<String, Object?> evalResult =
          (jsonDecode(nodeRes.stdout.toString().trim())
                  as Map<Object?, Object?>)
              .cast<String, Object?>();
      expect(evalResult['scriptBefore'], equals(0));
      expect(evalResult['scriptAfter'], equals(0));
      expect(evalResult['sourcesBefore'], equals(0));
      expect(
        evalResult['sourcesAfter'],
        isA<int>().having(
          (int v) => v,
          'sourcesAfter',
          greaterThanOrEqualTo(1),
        ),
      );
    },
  );

  testWidgets(
    'M19.13 (3 & 4): HardwareDeviceRackStrip compactSplitPane renders all 6 tracks in a horizontal SingleChildScrollView, and LiveStudioRightInspector Clip tab gates Audio Warp on Audio/Sampler clips',
    (WidgetTester tester) async {
      final TonaStudioController controller = await _createController(
        tester,
        'compact_rack_and_inspector_warp_gate',
        surfaceSize: const Size(1440.0, 900.0),
      );
      expect(controller.arrangementTrackStrips.length, equals(6));

      controller.dockingEngine.openRightDock(RightDockTab.inspector);

      await tester.pumpWidget(
        MaterialApp(
          debugShowCheckedModeBanner: false,
          home: Scaffold(
            body: Row(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                SizedBox(
                  width: 420.0,
                  child: HardwareDeviceRackStrip(
                    controller: controller,
                    studioTheme: StudioThemeData.nordicObsidian,
                    compactSplitPane: true,
                  ),
                ),
                Expanded(
                  child: LiveStudioRightInspector(
                    controller: controller,
                    width: 320.0,
                  ),
                ),
              ],
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Item (3): All 6 track selector pills are rendered inside horizontal SingleChildScrollView in compactSplitPane mode.
      expect(
        find.byKey(const Key('device_rack_compact_track_selector_scroll')),
        findsOneWidget,
      );
      for (int i = 0; i < 6; i++) {
        expect(
          find.byKey(Key('live_studio_track_select_$i')),
          findsOneWidget,
          reason:
              'Track pill $i must be present in compactSplitPane horizontal scroll strip',
        );
      }
      await tester.ensureVisible(
        find.byKey(const Key('live_studio_track_select_5')),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('live_studio_track_select_5')));
      await tester.pumpAndSettle();
      expect(controller.selectedInstrumentId, equals('clap'));

      // Item (4a): Switch Right Inspector to Clip tab on a Synth/Drum clip (isAudioClip: false).
      controller.selectTrackByIndex(1); // 'lead'
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(RightDockKeys.contextTabClip));
      await tester.pumpAndSettle();

      expect(
        find.byKey(const Key('inspector_clip_transpose_slider')),
        findsOneWidget,
      );
      expect(
        find.byKey(const Key('inspector_clip_reverse_switch')),
        findsNothing,
        reason: 'Reverse switch must be hidden for non-audio synth/MIDI clips',
      );
      expect(
        find.byKey(const Key('inspector_clip_warp_switch')),
        findsNothing,
        reason:
            'Warp Mode switch must be hidden for non-audio synth/MIDI clips',
      );
      expect(
        find.byKey(const Key('inspector_clip_source_bpm')),
        findsNothing,
        reason:
            'Source BPM slider must be hidden for non-audio synth/MIDI clips',
      );

      // Item (4a-drum): Procedural Drum step-pattern clip (`#intro · kick [x _ _ _]`, where Rust `!is_midi` sets `isAudioClip: true`) also hides sample-only warp controls.
      controller.arranger.insertClipBlock(
        const ArrangementClipBlock(
          clipId: 'kick_intro_pattern',
          trackId: 'kick',
          label: '#intro · kick [x _ _ _]',
          startBeat: 0.0,
          lengthBeats: 16.0,
          isAudioClip: true,
        ),
      );
      controller.selectArrangementClip('kick_intro_pattern', trackId: 'kick');
      await tester.pumpAndSettle();
      expect(
        find.byKey(const Key('inspector_clip_warp_switch')),
        findsNothing,
        reason:
            'Warp Mode switch must be hidden for procedural Drum step-pattern clips',
      );
      expect(
        find.byKey(const Key('inspector_clip_source_bpm')),
        findsNothing,
        reason:
            'Source BPM slider must be hidden for procedural Drum step-pattern clips',
      );
      expect(
        find.byKey(const Key('inspector_clip_reverse_switch')),
        findsNothing,
        reason:
            'Reverse switch must be hidden for procedural Drum step-pattern clips',
      );

      // Item (4b): Insert and select an Audio clip (isAudioClip: true) -> Warp Mode, Source BPM, & Reverse appear.
      controller.arranger.insertClipBlock(
        const ArrangementClipBlock(
          clipId: 'vocal_stem_audio',
          trackId: 'lead',
          label: 'vocal_stem.wav',
          name: 'vocal_stem.wav',
          startBeat: 0.0,
          lengthBeats: 16.0,
          isAudioClip: true,
        ),
      );
      controller.selectArrangementClip('vocal_stem_audio', trackId: 'lead');
      await tester.pumpAndSettle();

      expect(
        find.byKey(const Key('inspector_clip_warp_switch')),
        findsOneWidget,
        reason: 'Warp Mode switch must be visible for audio/sampler clips',
      );
      expect(
        find.byKey(const Key('inspector_clip_source_bpm')),
        findsOneWidget,
        reason: 'Source BPM slider must be visible for audio/sampler clips',
      );
      expect(
        find.byKey(const Key('inspector_clip_reverse_switch')),
        findsOneWidget,
        reason: 'Reverse switch must be visible for audio/sampler clips',
      );
    },
  );

  testWidgets(
    'M19.13 (5): View Switcher (Arrange, Mix, <> Code) and Bottom Detail Tab Pills (Devices, Notes, Drums) expose Semantics(button: true, selected: ..., label: ...)',
    (WidgetTester tester) async {
      final TonaStudioController controller = await _createController(
        tester,
        'semantics_view_switcher_and_detail_tabs',
        surfaceSize: const Size(1440.0, 900.0),
      );

      await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
      await tester.pumpAndSettle();

      // View Switcher initial state: Arrange is active when codeDrawerVisible is false.
      controller.setCodeDrawerVisible(false);
      await tester.pumpAndSettle();

      final Semantics arrangeSem = _ancestorSemanticsWithLabel(
        tester,
        find.byKey(const Key('view_switcher_arrange')),
        'Arrange',
      );
      final Semantics mixSem = _ancestorSemanticsWithLabel(
        tester,
        find.byKey(const Key('view_switcher_mix')),
        'Mix',
      );
      final Semantics codeSem = _ancestorSemanticsWithLabel(
        tester,
        find.byKey(const Key('view_switcher_code')),
        '<> Code',
      );

      expect(arrangeSem.properties.button, isTrue);
      expect(arrangeSem.properties.selected, isTrue);
      expect(mixSem.properties.button, isTrue);
      expect(mixSem.properties.selected, isFalse);
      expect(codeSem.properties.button, isTrue);
      expect(codeSem.properties.selected, isFalse);

      // Tap Mix view switcher -> Mix becomes selected.
      await tester.tap(find.byKey(const Key('view_switcher_mix')));
      await tester.pumpAndSettle();
      expect(
        _ancestorSemanticsWithLabel(
          tester,
          find.byKey(const Key('view_switcher_mix')),
          'Mix',
        ).properties.selected,
        isTrue,
      );

      // Bottom Detail Tab Pills: Devices, Notes, Drums.
      final Semantics devicesSemInitial = _ancestorSemanticsWithLabel(
        tester,
        find.byKey(BottomDetailTrayKeys.tabDevices),
        'Devices',
      );
      final Semantics notesSemInitial = _ancestorSemanticsWithLabel(
        tester,
        find.byKey(BottomDetailTrayKeys.patternSubModePianoRoll),
        'Notes',
      );
      final Semantics drumsSemInitial = _ancestorSemanticsWithLabel(
        tester,
        find.byKey(BottomDetailTrayKeys.patternSubModeDrumMatrix),
        'Drums',
      );

      expect(devicesSemInitial.properties.button, isTrue);
      expect(notesSemInitial.properties.button, isTrue);
      expect(drumsSemInitial.properties.button, isTrue);

      // Tap Drums tab pill -> Drums becomes selected.
      await tester.tap(
        find.byKey(BottomDetailTrayKeys.patternSubModeDrumMatrix),
      );
      await tester.pumpAndSettle();
      expect(
        _ancestorSemanticsWithLabel(
          tester,
          find.byKey(BottomDetailTrayKeys.patternSubModeDrumMatrix),
          'Drums',
        ).properties.selected,
        isTrue,
      );
      expect(
        _ancestorSemanticsWithLabel(
          tester,
          find.byKey(BottomDetailTrayKeys.tabDevices),
          'Devices',
        ).properties.selected,
        isFalse,
      );

      // Tap Devices tab pill -> Devices becomes selected.
      await tester.tap(find.byKey(BottomDetailTrayKeys.tabDevices));
      await tester.pumpAndSettle();
      expect(
        _ancestorSemanticsWithLabel(
          tester,
          find.byKey(BottomDetailTrayKeys.tabDevices),
          'Devices',
        ).properties.selected,
        isTrue,
      );
    },
  );
}
