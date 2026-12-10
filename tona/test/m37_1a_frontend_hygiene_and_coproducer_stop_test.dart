import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/studio_bridge_web.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';

import 'headless_message_pipe_transport.dart';
import 'test_font_loader.dart';

class _RecordingNodeSinkDriver extends WebAudioDriver
    implements WebAudioDriverNodeParameterSink {
  final List<(String nodeName, String paramName, double value)> nodeParams =
      <(String, String, double)>[];
  int legacyFilterCutoffCalls = 0;
  int legacyResonanceCalls = 0;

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
  void setFilterCutoff(double hz) {
    legacyFilterCutoffCalls++;
  }

  @override
  void setResonance(double q) {
    legacyResonanceCalls++;
  }

  @override
  void setNodeParameter(String nodeName, String paramName, double value) {
    nodeParams.add((nodeName, paramName, value));
  }
}

TonaRustBridge _openIsolatedNativeBridge(String tag) {
  final dir = Directory.systemTemp.createTempSync('tona_m37_1a_${tag}_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  return TonaRustBridge.open(storageDirPath: dir.path);
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('M37.1a Frontend Hygiene, wasm_error Honesty & Co-Producer Stop', () {
    test(
      '1. wasm_error keeps StudioBridgeWeb.isWasmReady false and surfaces SaveState.error on TonaStudioController',
      () async {
        final transport = HeadlessMessagePipeTransport(
          emitWasmReadyOnInit: false,
        );
        final webBridge = StudioBridgeWeb(transport: transport);
        addTearDown(webBridge.dispose);

        final offlineNative = TonaRustBridge.open(
          explicitLibraryPath: '/nonexistent/libtonalang_absent.so',
          serverBaseUrl: 'http://127.0.0.1:1',
        );
        addTearDown(offlineNative.dispose);

        final controller = TonaStudioController(
          bridge: offlineNative,
          webBridge: webBridge,
          webAudioDriver: _RecordingNodeSinkDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);

        final initFuture = controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        transport.emitFromWorker(<String, Object?>{
          'type': 'wasm_error',
          'error': 'LinkError: WebAssembly.instantiate(): import mismatch',
        });
        await initFuture;

        expect(webBridge.isWasmReady, isFalse);
        expect(webBridge.hasWasmError, isTrue);
        expect(
          webBridge.wasmErrorMessage,
          contains('LinkError: WebAssembly.instantiate()'),
        );
        expect(controller.saveState, isA<SaveStateError>());
        expect(
          (controller.saveState as SaveStateError).message,
          contains('WASM initialization error: LinkError'),
        );
      },
    );

    test(
      '2. Lane builders emit canonical song { #intro }, clip insertion uses empty audioPeaks, and sampler avoids auto-injecting amen_chop while routing canonical res',
      () async {
        final audioDriver = _RecordingNodeSinkDriver();
        final bridge = _openIsolatedNativeBridge('hygiene');
        final controller = TonaStudioController(
          bridge: bridge,
          webAudioDriver: audioDriver,
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        // (a) Spawn track -> emits clean single declaration with no phantom auto-inserted clip or synthetic [0.4, 0.7, 0.5, 0.8] peaks
        final offlineBridge = TonaRustBridge.open(
          explicitLibraryPath: '/nonexistent/libtonalang_absent.so',
          serverBaseUrl: 'http://127.0.0.1:1',
        );
        addTearDown(offlineBridge.dispose);
        final offlineCtrl = TonaStudioController(
          bridge: offlineBridge,
          webAudioDriver: _RecordingNodeSinkDriver(),
          initialIsPlaying: false,
        );
        addTearDown(offlineCtrl.dispose);
        offlineCtrl.spawnInstrument(
          varName: 'lead_arp',
          moduleType: 'PolySynth',
        );
        expect(
          offlineCtrl.trackFileSource('tracks/lead_arp.tona').trim(),
          equals('lead_arp = PolySynth()'),
        );
        final offlineClips = offlineCtrl.arranger.clipsForTrack('lead_arp');
        expect(offlineClips, isEmpty);

        controller.spawnInstrument(
          varName: 'lead_arp',
          moduleType: 'PolySynth',
        );
        final clips = controller.arranger.clipsForTrack('lead_arp');
        for (final clip in clips) {
          expect(
            clip.audioPeaks,
            isNot(equals(const <double>[0.4, 0.7, 0.5, 0.8])),
          );
          expect(
            clip.previewSteps,
            isNot(equals(const <double>[0.4, 0.7, 0.5, 0.8])),
          );
        }

        controller.spawnTrackFile('tracks/custom_lane.tona');
        final laneSrc = controller.trackFileSource('tracks/custom_lane.tona');
        expect(laneSrc.trim(), equals('custom_lane = PolySynth()'));
        expect(laneSrc, isNot(contains('1..5 #intro')));
        expect(laneSrc, isNot(contains('song {')));

        // (b) When no sample chop exists, mutators do NOT auto-inject 'amen_chop'
        expect(controller.activeSampleChop, isNull);
        controller.applySampleChopPresetPattern(
          SampleChopPresetPattern.jungleAmen,
        );
        controller.updateActiveSampleParameters(
          filterCutoffHz: 2400.0,
          filterResonance: 0.55,
        );
        controller.updateSampleChopStep(
          chopIndex: 0,
          stepIndex: 0,
          newStep: const SampleChopStep(stepIndex: 0, sliceIndex: 1),
        );
        controller.sliceSampleToDrumPattern(sampleVar: '', sliceCount: 8);
        expect(controller.activeSampleChop, isNull);
        expect(controller.sourceCode, isNot(contains('amen_chop')));

        // (c) Explicit spawn + updateActiveSampleParameters posts canonical StudioParamKeys.resonance to chop node without phantom master_filter
        controller.spawnSampleChopInstrument(
          varName: 'break_chop',
          samplePath: 'drum_break_120bpm.wav',
        );
        expect(controller.activeSampleChop?.instrumentId, equals('break_chop'));
        audioDriver.nodeParams.clear();
        audioDriver.legacyFilterCutoffCalls = 0;
        audioDriver.legacyResonanceCalls = 0;

        controller.updateActiveSampleParameters(
          filterCutoffHz: 3100.0,
          filterResonance: 0.64,
        );
        expect(
          audioDriver.nodeParams.any(
            (p) =>
                p.$1 == 'break_chop' &&
                p.$2 == StudioParamKeys.cutoff &&
                (p.$3 - 3100.0).abs() < 1e-3,
          ),
          isTrue,
        );
        expect(
          audioDriver.nodeParams.any(
            (p) =>
                p.$1 == 'break_chop' &&
                p.$2 == StudioParamKeys.resonance &&
                (p.$3 - 0.64).abs() < 1e-3,
          ),
          isTrue,
        );
        expect(
          audioDriver.nodeParams.any(
            (p) => p.$1 == StudioNodeKeys.masterFilter,
          ),
          isFalse,
        );
        expect(audioDriver.legacyFilterCutoffCalls, equals(0));
        expect(audioDriver.legacyResonanceCalls, equals(0));
      },
    );

    test(
      '3. Native executeNativeCommandAsync runs on a background Dart Isolate without blocking UI event loop',
      () async {
        final bridge = _openIsolatedNativeBridge('coproducer_isolate');
        addTearDown(bridge.dispose);
        expect(bridge.isNativeFfiBound, isTrue);

        var uiTimerFiredWhileNativeRunning = false;
        final uiTick = Timer(Duration.zero, () {
          uiTimerFiredWhileNativeRunning = true;
        });
        addTearDown(uiTick.cancel);

        final bgFuture = bridge.executeNativeCommandAsync(<String, dynamic>{
          'cmd': 'get_workspace_lens',
          'source': AppConstants.defaultStarterScript,
        });
        await Future<void>.delayed(Duration.zero);
        expect(uiTimerFiredWhileNativeRunning, isTrue);
        final bgResp = await bgFuture;
        expect(bgResp['status'], isNot(equals('error')));
      },
    );

    testWidgets(
      '4. Clicking Stop in AiCoProducerDrawer immediately cancels an in-flight Co-Producer turn and suppresses stale completion',
      (WidgetTester tester) async {
        final bridge = _openIsolatedNativeBridge('coproducer_stop');
        final controller = TonaStudioController(
          bridge: bridge,
          webAudioDriver: _RecordingNodeSinkDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SizedBox(
                width: 480,
                height: 700,
                child: AiCoProducerDrawer(controller: controller),
              ),
            ),
          ),
        );
        await tester.pump();

        final baselineSource = controller.sourceCode;
        final historyLenBefore = controller.agentHistory.length;
        final stalledCompleter = Completer<Map<String, dynamic>>();

        final inFlightTurn = controller.submitAgentPromptVerified(
          'Compose a 90s-stalled ambient pad',
          transportOverride: (_) => stalledCompleter.future,
        );
        await tester.pump();

        expect(controller.isAgentGenerating, isTrue);
        expect(controller.agentBusy, isTrue);
        final stopButton = find.byKey(const Key('agent_stop_turn_button'));
        expect(stopButton, findsOneWidget);

        // Clicking Stop must immediately mark isAgentGenerating = false and resolve inFlightTurn without waiting for stalledCompleter!
        await tester.tap(stopButton);
        await tester.pump();

        expect(controller.isAgentGenerating, isFalse);
        expect(controller.agentBusy, isFalse);

        final cancelledResult = await inFlightTurn;
        expect(cancelledResult.turn.reply, equals('Agent turn cancelled.'));
        expect(cancelledResult.proposedPatches, isEmpty);

        // Now resolve the stale background response and verify it is completely ignored
        stalledCompleter.complete(<String, dynamic>{
          'status': 'agent_reply',
          'reply': 'Stale completion that must be ignored',
          'proposed_code':
              '$baselineSource\nstale_pad = PolySynth(waveform: #sine)\n',
        });
        await tester.pump(const Duration(milliseconds: 20));

        expect(controller.isAgentGenerating, isFalse);
        expect(controller.sourceCode, equals(baselineSource));
        expect(controller.stagedAgentPatches, isEmpty);
        expect(controller.agentHistory.length, equals(historyLenBefore));
      },
    );
  });
}
